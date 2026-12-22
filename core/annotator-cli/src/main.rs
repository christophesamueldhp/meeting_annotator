use std::path::{Path, PathBuf};
use std::thread::sleep;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use clap::{ArgAction, Args, Parser, Subcommand, ValueEnum};

use annotator_core::aec::EchoCancel;
use annotator_core::asr::openrouter::{OpenRouterEngine, default_final_model, default_live_model};
use annotator_core::asr::whisper::{WhisperEngine, silence_native_logs};
use annotator_core::asr::{AsrEngine, AsrOptions, Lang};
use annotator_core::audio;
use annotator_core::config;
use annotator_core::diarize::SherpaDiarizer;
use annotator_core::live::{LiveEvent, LiveSession};
use annotator_core::models::{MODELS, ModelStore};
use annotator_core::notes::openrouter::{NOTES_REASONING, OpenRouterLlm, default_notes_model};
use annotator_core::notes::{self, LlmEngine, NoteTemplate, NotesLang, NotesOptions};
use annotator_core::openrouter::{
    API_BASE_URL_ENV, ASR_MODEL_ENV, ApiBaseUrl, NOTES_MODEL_ENV, OPENAI_API_KEY_ENV,
    OPENROUTER_API_KEY_ENV, PROVIDER_ENV,
};
use annotator_core::pipeline::{self, CancelToken, Engines, Event, Inputs, Options};
use annotator_core::transcript::{Transcript, format_timestamp};
use annotator_core::turns::ClipConfig;
use annotator_core::vad::{SileroStream, SileroVad};

#[derive(Parser)]
#[command(
    name = "annotator",
    version,
    about = "Meeting transcription with speaker separation, with local Whisper or an OpenAI-compatible server"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Clone, Copy, ValueEnum)]
enum EngineKind {
    Local,
    Openai,
    Openrouter,
    Custom,
}

#[derive(Clone, Copy, ValueEnum)]
enum EchoArg {
    Off,
    Aec,
    Full,
}

#[derive(Args)]
struct AsrArgs {
    /// Speech-recognition engine (defaults to local unless a provider/base URL is configured)
    #[arg(long, value_enum)]
    engine: Option<EngineKind>,
    /// Local model key (see `annotator models list`) or any model ID supported by the API provider
    #[arg(long)]
    model: Option<String>,
    /// Spoken language: id, en or auto
    #[arg(long, default_value = "id")]
    lang: String,
    /// OpenAI-compatible API base URL [env: ANNOTATOR_API_BASE_URL]
    #[arg(long)]
    base_url: Option<String>,
    /// Parallel requests when using an API
    #[arg(long, default_value_t = config::OPENROUTER_CONCURRENCY, value_parser = parse_concurrency)]
    concurrency: usize,
}

#[derive(Args)]
struct NotesArgs {
    /// Transcript JSON written by `transcribe`
    transcript: PathBuf,
    /// Language of the notes: id or en
    #[arg(long, default_value = "id")]
    lang: String,
    /// Note template: general, standup, one-on-one, client-discovery, tech-review, or executive-brief
    #[arg(long, default_value = "general", value_parser = parse_note_template)]
    template: NoteTemplate,
    /// Optional emphasis for the notes (up to 400 characters)
    #[arg(long, value_name = "TEXT")]
    focus: Option<String>,
    /// Any model ID supported by the API provider
    #[arg(long)]
    model: Option<String>,
    /// OpenAI-compatible API base URL [env: ANNOTATOR_API_BASE_URL]
    #[arg(long)]
    base_url: Option<String>,
    /// Let the model reason before answering on OpenRouter: true or false
    #[arg(long, default_value_t = NOTES_REASONING, action = ArgAction::Set)]
    reasoning: bool,
    /// Mask sensitive values locally before sending notes requests
    #[arg(long)]
    redact: bool,
    /// File with one extra term per line. Enables redaction
    #[arg(long, value_name = "PATH")]
    redact_terms: Option<PathBuf>,
    /// Output directory
    #[arg(long, default_value = ".")]
    out: PathBuf,
}

#[derive(Subcommand)]
enum Command {
    /// Transcribe a recording into a speaker-attributed transcript (JSON + Markdown)
    Transcribe {
        /// Recording, or the microphone track when --system is given
        audio: PathBuf,
        /// System-audio track of an online meeting; the first track is labelled "Saya"
        #[arg(long)]
        system: Option<PathBuf>,
        /// Number of speakers, if known (improves speaker separation). In dual-track mode
        /// (--system), this counts remote speakers only; the mic owner ("Saya") is excluded.
        #[arg(long, value_parser = clap::value_parser!(u64).range(1..=i32::MAX as u64))]
        speakers: Option<u64>,
        /// Echo cancellation of the microphone track (only with --system) [default: full]
        #[arg(long, value_enum)]
        echo_cancel: Option<EchoArg>,
        #[command(flatten)]
        asr: AsrArgs,
        /// Output directory
        #[arg(long, default_value = ".")]
        out: PathBuf,
    },
    /// Stream a file through the live draft transcriber
    Live {
        /// Recording to stream
        audio: PathBuf,
        #[command(flatten)]
        asr: AsrArgs,
        /// Playback speed: 1.0 = real time, 0 = as fast as possible
        #[arg(long, default_value_t = 1.0, value_parser = parse_speed)]
        speed: f64,
    },
    /// Write meeting notes from a transcript JSON using an OpenAI-compatible API
    Notes(NotesArgs),
    /// List or download model files
    Models {
        #[command(subcommand)]
        action: ModelsAction,
    },
}

#[derive(Subcommand)]
enum ModelsAction {
    /// List known models
    List,
    /// Download models (all of them when no key is given)
    Download { keys: Vec<String> },
}

enum EngineHandle {
    Local(WhisperEngine),
    Openrouter(OpenRouterEngine),
}

impl EngineHandle {
    fn asr(&self) -> &dyn AsrEngine {
        match self {
            EngineHandle::Local(e) => e,
            EngineHandle::Openrouter(e) => e,
        }
    }

    fn report_usage(&self) {
        if let EngineHandle::Openrouter(e) = self {
            let usage = e.usage();
            let tokens = if usage.prompt_tokens + usage.completion_tokens > 0 {
                format!(
                    ", {} prompt + {} completion tokens",
                    usage.prompt_tokens, usage.completion_tokens
                )
            } else {
                String::new()
            };
            eprintln!(
                "API usage: {:.0} s audio sent{tokens} ({})",
                usage.audio_seconds,
                self.asr().name()
            );
        }
    }
}

fn main() -> Result<()> {
    if let Ok(dir) = std::env::current_dir()
        && let Err(e) = dotenvy::from_path(dir.join(".env"))
        && !e.not_found()
    {
        return Err(e).context("reading .env");
    }
    silence_native_logs();
    let cli = Cli::parse();
    match cli.command {
        Command::Transcribe {
            audio,
            system,
            speakers,
            echo_cancel,
            asr,
            out,
        } => transcribe(
            &ModelStore::new(ModelStore::default_dir())?,
            &audio,
            system,
            speakers.map(|n| n as usize),
            echo_cancel,
            &asr,
            &out,
        ),
        Command::Live { audio, asr, speed } => live(
            &ModelStore::new(ModelStore::default_dir())?,
            &audio,
            &asr,
            speed,
        ),
        Command::Notes(args) => write_notes(&args),
        Command::Models { action } => models(action),
    }
}

fn parse_concurrency(s: &str) -> Result<usize, String> {
    s.parse::<std::num::NonZeroUsize>()
        .map(std::num::NonZeroUsize::get)
        .map_err(|_| "concurrency must be an integer greater than zero".into())
}

fn parse_speed(s: &str) -> Result<f64, String> {
    let speed: f64 = s.parse().map_err(|_| format!("invalid speed '{s}'"))?;
    if !speed.is_finite() || (speed != 0.0 && speed < 0.01) {
        return Err(format!(
            "speed must be 0 or a finite number >= 0.01, got {speed}"
        ));
    }
    Ok(if speed == 0.0 { 0.0 } else { speed })
}

fn asr_options(args: &AsrArgs) -> Result<AsrOptions> {
    let lang = Lang::parse(&args.lang)
        .with_context(|| format!("unknown language '{}' (use id, en or auto)", args.lang))?;
    Ok(AsrOptions {
        lang,
        ..Default::default()
    })
}

fn read_terms(path: &Path) -> Result<Vec<String>> {
    Ok(std::fs::read_to_string(path)
        .with_context(|| format!("reading {}", path.display()))?
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect())
}

fn nonblank_env_from(read_env: &impl Fn(&str) -> Option<String>, name: &str) -> Option<String> {
    read_env(name)
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

fn nonblank_env(name: &str) -> Option<String> {
    nonblank_env_from(&|key| std::env::var(key).ok(), name)
}

fn default_cloud_endpoint() -> Result<ApiBaseUrl> {
    default_cloud_endpoint_from(|key| std::env::var(key).ok())
}

fn default_cloud_endpoint_from(read_env: impl Fn(&str) -> Option<String>) -> Result<ApiBaseUrl> {
    if let Some(provider) = nonblank_env_from(&read_env, PROVIDER_ENV) {
        match provider.to_ascii_lowercase().as_str() {
            "openai" => return Ok(ApiBaseUrl::openai()),
            "openrouter" => return Ok(ApiBaseUrl::default()),
            "custom" => {
                let url = nonblank_env_from(&read_env, API_BASE_URL_ENV)
                    .with_context(|| format!("{PROVIDER_ENV}=custom requires {API_BASE_URL_ENV}"))?;
                return Ok(ApiBaseUrl::parse(&url)?);
            }
            "local" => {}
            other => {
                anyhow::bail!(
                    "unknown {PROVIDER_ENV} '{other}' (use openai, openrouter, custom, or local)"
                )
            }
        }
    }
    if nonblank_env_from(&read_env, OPENAI_API_KEY_ENV).is_some() {
        Ok(ApiBaseUrl::openai())
    } else if nonblank_env_from(&read_env, OPENROUTER_API_KEY_ENV).is_some() {
        Ok(ApiBaseUrl::default())
    } else {
        anyhow::bail!("notes require {OPENAI_API_KEY_ENV}, {OPENROUTER_API_KEY_ENV}, or --base-url")
    }
}

fn endpoint(explicit: Option<&str>) -> Result<Option<ApiBaseUrl>> {
    endpoint_from(explicit, |key| std::env::var(key).ok())
}

fn endpoint_from(
    explicit: Option<&str>,
    read_env: impl Fn(&str) -> Option<String>,
) -> Result<Option<ApiBaseUrl>> {
    if let Some(url) = explicit {
        return Ok(Some(ApiBaseUrl::parse(url)?));
    }
    Ok(nonblank_env_from(&read_env, API_BASE_URL_ENV)
        .map(|value| ApiBaseUrl::parse(&value))
        .transpose()?)
}

fn asr_endpoint(args: &AsrArgs) -> Result<Option<ApiBaseUrl>> {
    asr_endpoint_from(args, |key| std::env::var(key).ok())
}

fn asr_endpoint_from(
    args: &AsrArgs,
    read_env: impl Fn(&str) -> Option<String>,
) -> Result<Option<ApiBaseUrl>> {
    match args.engine {
        Some(EngineKind::Local) => {
            ensure!(
                args.base_url.is_none(),
                "--base-url cannot be combined with --engine local"
            );
            return Ok(None);
        }
        Some(EngineKind::Openai) => {
            ensure!(
                args.base_url.is_none(),
                "--base-url cannot be combined with --engine openai"
            );
            return Ok(Some(ApiBaseUrl::openai()));
        }
        Some(EngineKind::Openrouter) => {
            ensure!(
                args.base_url.is_none(),
                "--base-url cannot be combined with --engine openrouter"
            );
            return Ok(Some(ApiBaseUrl::default()));
        }
        Some(EngineKind::Custom) => {
            let url = args
                .base_url
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
                .or_else(|| nonblank_env_from(&read_env, API_BASE_URL_ENV))
                .with_context(|| {
                    format!("--engine custom requires --base-url or {API_BASE_URL_ENV}")
                })?;
            return Ok(Some(ApiBaseUrl::parse(&url)?));
        }
        None => {}
    }
    if let Some(url) = args.base_url.as_deref() {
        return Ok(Some(ApiBaseUrl::parse(url)?));
    }
    if let Some(provider) = nonblank_env_from(&read_env, PROVIDER_ENV) {
        return match provider.to_ascii_lowercase().as_str() {
            "local" => Ok(None),
            "openai" => Ok(Some(ApiBaseUrl::openai())),
            "openrouter" => Ok(Some(ApiBaseUrl::default())),
            "custom" => {
                let url = nonblank_env_from(&read_env, API_BASE_URL_ENV)
                    .with_context(|| format!("{PROVIDER_ENV}=custom requires {API_BASE_URL_ENV}"))?;
                Ok(Some(ApiBaseUrl::parse(&url)?))
            }
            other => {
                anyhow::bail!(
                    "unknown {PROVIDER_ENV} '{other}' (use openai, openrouter, custom, or local)"
                )
            }
        };
    }
    if let Some(url) = nonblank_env_from(&read_env, API_BASE_URL_ENV) {
        return Ok(Some(ApiBaseUrl::parse(&url)?));
    }
    if nonblank_env_from(&read_env, OPENAI_API_KEY_ENV).is_some() {
        return Ok(Some(ApiBaseUrl::openai()));
    }
    if nonblank_env_from(&read_env, OPENROUTER_API_KEY_ENV).is_some() {
        return Ok(Some(ApiBaseUrl::default()));
    }
    Ok(None)
}

fn asr_engine(
    store: &ModelStore,
    args: &AsrArgs,
    default_local: &str,
    live: bool,
) -> Result<EngineHandle> {
    if let Some(base_url) = asr_endpoint(args)? {
        let env_model = nonblank_env(ASR_MODEL_ENV);
        let model = args
            .model
            .as_deref()
            .or(env_model.as_deref())
            .unwrap_or_else(|| {
                if live {
                    default_live_model(&base_url)
                } else {
                    default_final_model(&base_url)
                }
            });
        let key = std::env::var(base_url.key_env()).unwrap_or_default();
        return Ok(EngineHandle::Openrouter(OpenRouterEngine::for_endpoint(
            model, &base_url, &key,
        )?));
    }
    let key = args.model.as_deref().unwrap_or(default_local);
    Ok(EngineHandle::Local(WhisperEngine::load(
        &store.path(key)?,
        key,
        config::default_threads(),
    )?))
}

fn ensure_input_file(path: &Path) -> Result<()> {
    let meta = std::fs::metadata(path).with_context(|| format!("reading {}", path.display()))?;
    ensure!(meta.is_file(), "{} is not a regular file", path.display());
    Ok(())
}

fn transcribe(
    store: &ModelStore,
    audio_path: &Path,
    system: Option<PathBuf>,
    speakers: Option<usize>,
    echo: Option<EchoArg>,
    args: &AsrArgs,
    out: &Path,
) -> Result<()> {
    let asr = asr_options(args)?;
    ensure_input_file(audio_path)?;
    if let Some(sys) = system.as_deref() {
        ensure_input_file(sys)?;
    }
    let engine = asr_engine(store, args, config::default_final_model(), false)?;
    let opts = Options {
        asr,
        num_speakers: speakers,
        concurrency: match &engine {
            EngineHandle::Local(_) => 1,
            EngineHandle::Openrouter(_) => args.concurrency,
        },
        clips: ClipConfig::default(),
        echo: match echo {
            Some(EchoArg::Off) => EchoCancel::Off,
            Some(EchoArg::Aec) => EchoCancel::Aec,
            Some(EchoArg::Full) => EchoCancel::Full,
            None => Options::default().echo,
        },
    };
    let diarizer = SherpaDiarizer::from_store(store)?;
    let vad = SileroVad::new(&store.path(config::VAD_MODEL)?)?;
    let engines = Engines {
        asr: engine.asr(),
        diarizer: &diarizer,
        vad: &vad,
    };
    let started = Instant::now();
    let on_event = |event: Event| match event {
        Event::Stage(stage) => eprintln!("[{:>6.1}s] {stage}", started.elapsed().as_secs_f64()),
        Event::Clips { done, total } => {
            eprint!("\r  clips {done}/{total}");
            if done == total {
                eprintln!();
            }
        }
        Event::Warning(w) => eprintln!("warning: {w}"),
    };
    let inputs = Inputs {
        main: audio_path.to_path_buf(),
        system,
    };
    let result = pipeline::run(&inputs, &engines, &opts, &CancelToken::default(), &on_event);
    engine.report_usage();
    let transcript = result?;

    std::fs::create_dir_all(out)?;
    let stem = audio_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("transcript");
    let (json, md) = (
        out.join(format!("{stem}.json")),
        out.join(format!("{stem}.md")),
    );
    std::fs::write(&json, transcript.to_json())?;
    std::fs::write(&md, transcript.to_markdown())?;
    let elapsed = started.elapsed().as_secs_f64();
    eprintln!(
        "wrote {} and {} ({} segments, {:.0} s audio in {:.0} s, RTF {:.2})",
        json.display(),
        md.display(),
        transcript.segments.len(),
        transcript.audio.duration_s,
        elapsed,
        elapsed / transcript.audio.duration_s.max(1e-9)
    );
    Ok(())
}

fn live(store: &ModelStore, audio_path: &Path, args: &AsrArgs, speed: f64) -> Result<()> {
    let asr = asr_options(args)?;
    ensure_input_file(audio_path)?;
    let engine = asr_engine(store, args, config::LIVE_MODEL, true)?;
    let vad = SileroStream::for_live_draft(&store.path(config::VAD_MODEL)?)?;
    let session = LiveSession::new(engine.asr(), Box::new(vad), asr);
    let result = run_live(session, audio_path, speed);
    engine.report_usage();
    if result? {
        anyhow::bail!("live transcription had errors");
    }
    Ok(())
}

fn parse_note_template(value: &str) -> Result<NoteTemplate, String> {
    NoteTemplate::parse(value).ok_or_else(|| {
        format!(
            "unknown note template '{value}' (use general, standup, one-on-one, client-discovery, tech-review, or executive-brief)"
        )
    })
}

fn write_notes(args: &NotesArgs) -> Result<()> {
    let path = &args.transcript;
    let lang = NotesLang::parse(&args.lang)
        .with_context(|| format!("unknown notes language '{}' (use id or en)", args.lang))?;
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let transcript =
        Transcript::from_json(&text).with_context(|| format!("parsing {}", path.display()))?;
    let terms = args.redact_terms.as_deref().map(read_terms).transpose()?;
    let base_url = match endpoint(args.base_url.as_deref())? {
        Some(url) => url,
        None => default_cloud_endpoint()?,
    };
    let key = std::env::var(base_url.key_env()).unwrap_or_default();
    let env_model = nonblank_env(NOTES_MODEL_ENV);
    let model = args
        .model
        .as_deref()
        .or(env_model.as_deref())
        .unwrap_or_else(|| default_notes_model(&base_url));
    let llm = OpenRouterLlm::for_endpoint(model, &base_url, &key)?.with_reasoning(args.reasoning);
    let started = Instant::now();
    let result = notes::generate_with_options(
        &transcript.segments,
        NotesOptions {
            lang,
            template: args.template,
            context: &notes::AnnotationContext::default(),
            focus: args.focus.as_deref(),
            redaction_terms: terms.as_deref().or(args.redact.then_some(&[])),
        },
        &llm,
        &CancelToken::default(),
    );
    let (prompt, completion) = llm.tokens();
    eprintln!(
        "API usage: {prompt} prompt + {completion} completion tokens ({}) in {:.1} s",
        llm.name(),
        started.elapsed().as_secs_f64()
    );
    let (notes, redacted_items) = result?;
    if redacted_items > 0 {
        let item = if redacted_items == 1 { "item" } else { "items" };
        eprintln!("Shielded {redacted_items} sensitive {item} before sending notes requests.");
    }
    let out = &args.out;
    std::fs::create_dir_all(out)?;
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("transcript");
    let (json, md) = (
        out.join(format!("{stem}.notes.json")),
        out.join(format!("{stem}.notes.md")),
    );
    std::fs::write(&json, notes.to_json())?;
    std::fs::write(&md, notes.to_markdown())?;
    eprintln!("wrote {} and {}", json.display(), md.display());
    Ok(())
}

fn run_live(mut session: LiveSession, audio_path: &Path, speed: f64) -> Result<bool> {
    let pcm = audio::load_16k(audio_path)?;
    let started = Instant::now();
    let mut had_error = false;
    let mut print = |events: Vec<annotator_core::Result<LiveEvent>>| {
        for event in events {
            match event {
                Ok(e) => {
                    let wall = started.elapsed().as_secs_f64();
                    let lag = if speed > 0.0 {
                        format!(" ({:+.1}s)", wall - e.end / speed)
                    } else {
                        String::new()
                    };
                    println!(
                        "[{} - {}]{lag} {}",
                        format_timestamp(e.start),
                        format_timestamp(e.end),
                        e.text
                    );
                }
                Err(e) => {
                    eprintln!("error: {e}");
                    had_error = true;
                }
            }
        }
    };
    let chunk = audio::SAMPLE_RATE as usize / 10;
    for (i, samples) in pcm.chunks(chunk).enumerate() {
        if speed > 0.0
            && let Ok(due) = Duration::try_from_secs_f64((i + 1) as f64 * 0.1 / speed)
            && let Some(wait) = due.checked_sub(started.elapsed())
        {
            sleep(wait);
        }
        print(session.push(samples));
    }
    print(session.finish());
    Ok(had_error)
}

fn models(action: ModelsAction) -> Result<()> {
    match action {
        ModelsAction::List => {
            for m in MODELS {
                println!("{:30} {}", m.key, m.file);
            }
        }
        ModelsAction::Download { keys } => {
            let store = ModelStore::new(ModelStore::default_dir())?;
            let keys: Vec<String> = if keys.is_empty() {
                MODELS.iter().map(|m| m.key.to_owned()).collect()
            } else {
                keys
            };
            for key in keys {
                println!("{}", store.path(&key)?.display());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_rejects_zero_concurrency() {
        assert!(
            Cli::try_parse_from([
                "annotator",
                "transcribe",
                "meeting.wav",
                "--concurrency",
                "0"
            ])
            .is_err()
        );
        assert!(
            Cli::try_parse_from([
                "annotator",
                "transcribe",
                "meeting.wav",
                "--concurrency",
                "1"
            ])
            .is_ok()
        );
    }

    #[test]
    fn parse_speed_rejects_negative_subnormal_and_non_finite() {
        assert!(parse_speed("-1").is_err());
        assert!(parse_speed("nan").is_err());
        assert!(parse_speed("inf").is_err());
        assert!(parse_speed("1e-320").is_err());
        assert!(parse_speed("0.005").is_err());
        assert_eq!(parse_speed("0"), Ok(0.0));
        assert_eq!(parse_speed("-0.0"), Ok(0.0));
        assert_eq!(parse_speed("0.01"), Ok(0.01));
        assert_eq!(parse_speed("1.5"), Ok(1.5));
    }

    #[test]
    fn cli_clamps_speakers_range() {
        assert!(
            Cli::try_parse_from(["annotator", "transcribe", "meeting.wav", "--speakers", "0"])
                .is_err()
        );
        let overflow = (i32::MAX as u64 + 1).to_string();
        assert!(
            Cli::try_parse_from([
                "annotator",
                "transcribe",
                "meeting.wav",
                "--speakers",
                &overflow
            ])
            .is_err()
        );
        assert!(
            Cli::try_parse_from([
                "annotator",
                "transcribe",
                "meeting.wav",
                "--speakers",
                &i32::MAX.to_string()
            ])
            .is_ok()
        );
    }

    #[test]
    fn notes_command_defaults_to_general_and_accepts_template_aliases() {
        let args = ["annotator", "notes", "meeting.json"];
        for (flag, expected) in [
            (vec![], NoteTemplate::General),
            (
                vec!["--template", "client-discovery"],
                NoteTemplate::ClientDiscovery,
            ),
            (vec!["--template", "1on1"], NoteTemplate::OneOnOne),
            (
                vec!["--template", "executive_brief"],
                NoteTemplate::ExecutiveBrief,
            ),
        ] {
            let cli = Cli::try_parse_from(args.into_iter().chain(flag)).unwrap();
            let Command::Notes(NotesArgs { template, .. }) = cli.command else {
                unreachable!()
            };
            assert_eq!(template, expected);
        }
        assert!(Cli::try_parse_from(args.into_iter().chain(["--template", "retro"])).is_err());
    }

    #[test]
    fn base_url_selects_the_api_engine_for_transcribe_and_live() {
        let custom = "http://localhost:8000/v1";
        for name in ["transcribe", "live"] {
            let cli = Cli::try_parse_from(["annotator", name, "meeting.wav", "--base-url", custom])
                .unwrap();
            let asr = match cli.command {
                Command::Transcribe { asr, .. } | Command::Live { asr, .. } => asr,
                _ => unreachable!(),
            };
            assert_eq!(asr_endpoint(&asr).unwrap().unwrap().as_str(), custom);
        }
        let cli = Cli::try_parse_from(["annotator", "notes", "meeting.json", "--base-url", custom])
            .unwrap();
        let Command::Notes(NotesArgs { base_url, .. }) = cli.command else {
            unreachable!()
        };
        assert_eq!(
            endpoint(base_url.as_deref()).unwrap().unwrap().as_str(),
            custom
        );
        let error = endpoint(Some("https://user:secret@localhost/v1")).unwrap_err();
        assert!(!error.to_string().contains("secret"));
    }

    #[test]
    fn default_cloud_endpoint_handles_local_provider_and_missing_keys() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |key: &str| {
                pairs
                    .iter()
                    .find_map(|(k, v)| (*k == key).then(|| (*v).to_owned()))
            }
        };

        assert_eq!(
            default_cloud_endpoint_from(env(&[
                (PROVIDER_ENV, "local"),
                (OPENAI_API_KEY_ENV, "sk-openai"),
            ]))
            .unwrap(),
            ApiBaseUrl::openai()
        );
        assert_eq!(
            default_cloud_endpoint_from(env(&[
                (PROVIDER_ENV, "local"),
                (OPENROUTER_API_KEY_ENV, "sk-or"),
            ]))
            .unwrap(),
            ApiBaseUrl::default()
        );
        let err = default_cloud_endpoint_from(env(&[(PROVIDER_ENV, "local")])).unwrap_err();
        assert!(err.to_string().contains("--base-url"), "{err}");
        let err = default_cloud_endpoint_from(env(&[])).unwrap_err();
        assert!(err.to_string().contains(OPENAI_API_KEY_ENV), "{err}");
    }

    #[test]
    fn asr_endpoint_honors_precedence_and_explicit_engine_isolation() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |key: &str| {
                pairs
                    .iter()
                    .find_map(|(k, v)| (*k == key).then(|| (*v).to_owned()))
            }
        };
        let parse_asr = |argv: &[&str]| {
            let cli = Cli::try_parse_from(argv).unwrap();
            match cli.command {
                Command::Transcribe { asr, .. } | Command::Live { asr, .. } => asr,
                _ => unreachable!(),
            }
        };

        let bare = parse_asr(&["annotator", "transcribe", "meeting.wav"]);
        assert_eq!(
            asr_endpoint_from(
                &bare,
                env(&[
                    (PROVIDER_ENV, "local"),
                    (API_BASE_URL_ENV, "http://localhost:8000/v1"),
                    (OPENAI_API_KEY_ENV, "sk-openai"),
                ])
            )
            .unwrap(),
            None
        );
        assert_eq!(
            asr_endpoint_from(
                &bare,
                env(&[
                    (API_BASE_URL_ENV, "http://localhost:8000/v1"),
                    (OPENAI_API_KEY_ENV, "sk-openai"),
                ])
            )
            .unwrap()
            .unwrap()
            .as_str(),
            "http://localhost:8000/v1"
        );
        assert_eq!(
            asr_endpoint_from(
                &bare,
                env(&[
                    (OPENAI_API_KEY_ENV, "sk-openai"),
                    (OPENROUTER_API_KEY_ENV, "sk-or"),
                ])
            )
            .unwrap(),
            Some(ApiBaseUrl::openai())
        );
        assert_eq!(
            asr_endpoint_from(&bare, env(&[(OPENROUTER_API_KEY_ENV, "sk-or")])).unwrap(),
            Some(ApiBaseUrl::default())
        );
        assert_eq!(asr_endpoint_from(&bare, env(&[])).unwrap(), None);

        let openai = parse_asr(&[
            "annotator",
            "transcribe",
            "meeting.wav",
            "--engine",
            "openai",
        ]);
        assert_eq!(
            asr_endpoint_from(
                &openai,
                env(&[(API_BASE_URL_ENV, "http://localhost:8000/v1")])
            )
            .unwrap(),
            Some(ApiBaseUrl::openai())
        );
        let openrouter = parse_asr(&[
            "annotator",
            "transcribe",
            "meeting.wav",
            "--engine",
            "openrouter",
        ]);
        assert_eq!(
            asr_endpoint_from(
                &openrouter,
                env(&[(API_BASE_URL_ENV, "http://localhost:8000/v1")])
            )
            .unwrap(),
            Some(ApiBaseUrl::default())
        );

        for engine in ["local", "openai", "openrouter"] {
            let conflicting = parse_asr(&[
                "annotator",
                "transcribe",
                "meeting.wav",
                "--engine",
                engine,
                "--base-url",
                "http://localhost:8000/v1",
            ]);
            assert!(
                asr_endpoint_from(&conflicting, env(&[])).is_err(),
                "{engine}"
            );
        }

        let custom_flag = parse_asr(&[
            "annotator",
            "transcribe",
            "meeting.wav",
            "--engine",
            "custom",
            "--base-url",
            "http://localhost:8000/v1",
            "--model",
            "my-custom-whisper",
        ]);
        assert_eq!(custom_flag.model.as_deref(), Some("my-custom-whisper"));
        assert_eq!(
            asr_endpoint_from(&custom_flag, env(&[]))
                .unwrap()
                .unwrap()
                .as_str(),
            "http://localhost:8000/v1"
        );

        let custom_env = parse_asr(&[
            "annotator",
            "transcribe",
            "meeting.wav",
            "--engine",
            "custom",
        ]);
        assert_eq!(
            asr_endpoint_from(
                &custom_env,
                env(&[(API_BASE_URL_ENV, "https://models.internal/v1")])
            )
            .unwrap()
            .unwrap()
            .as_str(),
            "https://models.internal/v1"
        );
        assert!(asr_endpoint_from(&custom_env, env(&[])).is_err());
    }

    #[test]
    fn live_and_transcribe_validate_options_and_inputs_before_loading_models() {
        let dir = std::env::temp_dir().join(format!(
            "annotator-cli-validate-{}",
            std::process::id()
        ));
        let store = ModelStore::new(dir.clone()).unwrap();
        let missing = dir.join("missing.wav");

        let bad_lang = AsrArgs {
            engine: Some(EngineKind::Local),
            model: None,
            lang: "fr".into(),
            base_url: None,
            concurrency: 1,
        };
        let err = live(&store, &missing, &bad_lang, 0.0).unwrap_err();
        assert!(err.to_string().contains("unknown language"), "{err}");

        let valid_local = AsrArgs {
            engine: Some(EngineKind::Local),
            model: None,
            lang: "id".into(),
            base_url: None,
            concurrency: 1,
        };
        let err = live(&store, &missing, &valid_local, 0.0).unwrap_err();
        assert!(err.to_string().contains("reading"), "{err}");

        let err = transcribe(&store, &missing, None, None, None, &valid_local, &dir).unwrap_err();
        assert!(err.to_string().contains("reading"), "{err}");

        assert!(!dir.exists());
        std::fs::create_dir_all(&dir).unwrap();
        let existing = dir.join("mic.wav");
        std::fs::write(&existing, b"not-audio").unwrap();
        let err = transcribe(
            &store,
            &existing,
            Some(missing),
            None,
            None,
            &valid_local,
            &dir,
        )
        .unwrap_err();
        assert!(err.to_string().contains("reading"), "{err}");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
