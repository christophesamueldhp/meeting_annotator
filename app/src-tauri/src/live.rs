use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, TrySendError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use annotator_core::asr::openrouter::OpenRouterEngine;
use annotator_core::asr::{AsrEngine, AsrOptions};
use annotator_core::audio::{SAMPLE_RATE, seconds};
use annotator_core::config;
use annotator_core::filters::clean_transcription;
use annotator_core::models::ModelStore;
use annotator_core::openrouter::ApiBaseUrl;
use annotator_core::pipeline::CancelToken;
use annotator_core::vad::{SileroStream, StreamingVad, Utterance};
use serde::Serialize;

use crate::engine_cache::{EngineCache, EngineLease};
use crate::recorder::{DraftAudio, Track};
use crate::settings::Settings;
use crate::setup::Asr;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DraftLine {
    pub track: Track,
    pub start: f64,
    pub end: f64,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum LiveMsg {
    Line(DraftLine),
    Error(String),
}

#[derive(Clone)]
pub struct Config {
    backend: Backend,
    vad_model: PathBuf,
    options: AsrOptions,
}

#[derive(Clone)]
enum Backend {
    Remote {
        base_url: ApiBaseUrl,
        api_key: String,
        model_override: Option<String>,
    },
    Local(LocalModel),
}

#[derive(Clone)]
struct LocalModel {
    key: &'static str,
    path: PathBuf,
}

impl Backend {
    fn select(asr: &Asr, store: &ModelStore, local_live_draft: bool) -> Option<Self> {
        match asr {
            Asr::Remote {
                base_url,
                api_key,
                model_override,
            } => Some(Self::Remote {
                base_url: base_url.clone(),
                api_key: api_key.clone(),
                model_override: model_override.clone(),
            }),
            Asr::Local if local_live_draft => [config::LIVE_MODEL, config::default_final_model()]
                .into_iter()
                .find_map(|key| store.ready_path(key).ok().flatten().map(|path| (key, path)))
                .map(|(key, path)| Self::Local(LocalModel { key, path })),
            Asr::Local | Asr::Unavailable(_) => None,
        }
    }

    fn engine(&self, lease: &EngineLease) -> Result<Arc<dyn AsrEngine>, String> {
        match self {
            Self::Remote {
                base_url,
                api_key,
                model_override,
            } => {
                let model =
                    crate::setup::remote_asr_model(base_url, model_override.as_deref(), true);
                let asr = OpenRouterEngine::for_endpoint(&model, base_url, api_key)
                    .map_err(|e| e.to_string())?;
                Ok(Arc::new(asr.with_backoff(Duration::ZERO)))
            }
            Self::Local(model) => Ok(lease
                .whisper(model.key, &model.path)
                .map_err(|e| e.to_string())?),
        }
    }
}

impl Config {
    pub fn for_recording(asr: &Asr, store: &ModelStore, settings: &Settings) -> Option<Self> {
        let backend = Backend::select(asr, store, settings.local_live_draft);
        if backend.is_none() && matches!(asr, Asr::Local) && settings.local_live_draft {
            crate::log::warn(
                "local live draft disabled because no verified Whisper model is available",
            );
        }
        let backend = backend?;
        let Some(vad_model) = store.ready_path(config::VAD_MODEL).ok().flatten() else {
            crate::log::warn("live draft disabled because no verified VAD model is available");
            return None;
        };
        Some(Self {
            backend,
            vad_model,
            options: settings.asr_options(),
        })
    }
}

const DRAFT_QUEUE_CAPACITY: usize = 64;

struct DraftUtterance {
    start: f64,
    end: f64,
    pcm: Vec<f32>,
}

fn with_utterances(
    mut vad: Box<dyn StreamingVad>,
    audio: Receiver<DraftAudio>,
    cancel: &CancelToken,
    emit: &(dyn Fn(LiveMsg) + Sync),
    transcribe: impl FnOnce(Receiver<DraftUtterance>),
) {
    let (send, receive) = mpsc::sync_channel(DRAFT_QUEUE_CAPACITY);
    use std::sync::atomic::{AtomicBool, Ordering};

    struct Finish<'a>(&'a AtomicBool);
    impl Drop for Finish<'_> {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Release);
        }
    }

    let finished = AtomicBool::new(false);
    thread::scope(|scope| {
        let done = &finished;
        scope.spawn(move || {
            let mut saturated = false;
            let frame_seconds = |n: u64| n as f64 / f64::from(SAMPLE_RATE);
            let mut enqueue = |utterances: Vec<Utterance>, base, last| {
                for (start, pcm) in utterances {
                    let base = frame_seconds(base);
                    let end = (base + start + seconds(pcm.len())).min(frame_seconds(last));
                    let draft = DraftUtterance { start: (base + start).min(end), end, pcm };
                    match send.try_send(draft) {
                        Ok(()) => saturated = false,
                        Err(TrySendError::Disconnected(_)) => return false,
                        Err(TrySendError::Full(_)) if !saturated => {
                            saturated = true;
                            emit(LiveMsg::Error("Live draft is falling behind. The full recording is still being saved.".into()));
                        }
                        Err(TrySendError::Full(_)) => {}
                    }
                }
                true
            };
            let mut base = 0;
            let mut next_frame = 0;
            let mut resumed_at = None;
            while !cancel.is_cancelled() && !done.load(std::sync::atomic::Ordering::Acquire) {
                let chunk = match audio.recv_timeout(Duration::from_millis(100)) {
                    Ok(chunk) => chunk,
                    Err(RecvTimeoutError::Timeout) => continue,
                    Err(RecvTimeoutError::Disconnected) => break,
                };
                if chunk.start_frame != next_frame || chunk.resumed_at != resumed_at {
                    if !enqueue(vad.flush(), base, next_frame) {
                        break;
                    }
                    base = chunk.start_frame;
                    resumed_at = chunk.resumed_at;
                }
                next_frame = chunk.start_frame.saturating_add(chunk.pcm.len() as u64);
                if !enqueue(vad.push(&chunk.pcm), base, next_frame) {
                    break;
                }
            }
        });
        let _finish = Finish(&finished);
        transcribe(receive);
    });
}

fn draft_lines(
    asr: &dyn AsrEngine,
    mut options: AsrOptions,
    track: Track,
    queue: Receiver<DraftUtterance>,
    cancel: &CancelToken,
    emit: &dyn Fn(LiveMsg),
) {
    options.greedy = true;
    let mut failing = false;
    while !cancel.is_cancelled() {
        let Ok(utterance) = queue.recv() else { break };
        if cancel.is_cancelled() {
            break;
        }
        let result = asr.transcribe(&utterance.pcm, &options, cancel);
        if cancel.is_cancelled() {
            break;
        }
        match result {
            Ok(text) => {
                if let Some(text) = clean_transcription(&text) {
                    failing = false;
                    emit(LiveMsg::Line(DraftLine {
                        track,
                        start: utterance.start,
                        end: utterance.end,
                        text,
                    }));
                }
            }
            Err(e) if !failing => {
                failing = true;
                emit(LiveMsg::Error(e.to_string()));
            }
            _ => {}
        }
    }
}

#[cfg(test)]
fn run(
    asr: &dyn AsrEngine,
    vad: Box<dyn StreamingVad>,
    options: AsrOptions,
    track: Track,
    audio: Receiver<DraftAudio>,
    cancel: &CancelToken,
    emit: &(dyn Fn(LiveMsg) + Sync),
) {
    with_utterances(vad, audio, cancel, emit, |queue| {
        draft_lines(asr, options, track, queue, cancel, emit);
    });
}

pub(crate) fn spawn(
    track: Track,
    config: Config,
    engines: Arc<EngineCache>,
    audio: Receiver<DraftAudio>,
    cancel: CancelToken,
    emit: impl Fn(LiveMsg) + Send + Sync + 'static,
) -> JoinHandle<()> {
    thread::spawn(move || {
        if cancel.is_cancelled() {
            return;
        }
        let lease = engines.acquire();
        match SileroStream::for_live_draft(&config.vad_model) {
            Ok(vad) => with_utterances(Box::new(vad), audio, &cancel, &emit, |queue| match config
                .backend
                .engine(&lease)
            {
                Ok(asr) => draft_lines(asr.as_ref(), config.options, track, queue, &cancel, &emit),
                Err(e) if !cancel.is_cancelled() => {
                    emit(LiveMsg::Error(e));
                }
                Err(_) => {}
            }),
            Err(e) if !cancel.is_cancelled() => emit(LiveMsg::Error(e.to_string())),
            Err(_) => {}
        }
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::sync::mpsc;
    use std::time::Instant;

    use annotator_core::asr::Lang;
    use annotator_core::vad::Utterance;

    use super::*;
    #[test]
    fn local_drafts_only_select_verified_models_and_prefer_the_live_model() {
        let dir = tempfile::tempdir().unwrap();
        let store = ModelStore::new(dir.path()).unwrap();
        let write_model = |key| {
            let model = ModelStore::find(key).unwrap();
            let path = dir.path().join(model.file);
            std::fs::write(&path, b"model fixture").unwrap();
            std::fs::write(
                dir.path().join(format!("{}.verified", model.file)),
                model.sha256,
            )
            .unwrap();
            path
        };
        assert!(Backend::select(&Asr::Local, &store, true).is_none());
        let fallback = write_model(config::default_final_model());
        assert!(Backend::select(&Asr::Local, &store, false).is_none());
        assert!(
            matches!(Backend::select(&Asr::Local, &store, true), Some(Backend::Local(model))
            if model.key == config::default_final_model() && model.path == fallback)
        );

        let live = write_model(config::LIVE_MODEL);
        assert!(
            matches!(Backend::select(&Asr::Local, &store, true), Some(Backend::Local(model))
            if model.key == config::LIVE_MODEL && model.path == live)
        );
        let config = Config::for_recording(&Asr::Local, &store, &Settings::default());
        assert!(config.is_none());
        let vad = write_model(config::VAD_MODEL);
        let settings = Settings {
            local_live_draft: true,
            ..Settings::default()
        };
        let config = Config::for_recording(&Asr::Local, &store, &settings).unwrap();
        assert_eq!(config.vad_model, vad);
        assert!(matches!(config.backend, Backend::Local(_)));
    }

    struct PerChunk(f64);
    impl StreamingVad for PerChunk {
        fn push(&mut self, pcm: &[f32]) -> Vec<Utterance> {
            let start = self.0;
            self.0 += 1.0;
            vec![(start, pcm.to_vec())]
        }
        fn flush(&mut self) -> Vec<Utterance> {
            self.0 = 0.0;
            Vec::new()
        }
    }

    struct Script {
        replies: Mutex<Vec<Option<&'static str>>>,
        options: Mutex<Vec<AsrOptions>>,
    }

    impl Script {
        fn new(replies: Vec<Option<&'static str>>) -> Self {
            Self {
                replies: Mutex::new(replies),
                options: Mutex::default(),
            }
        }
    }

    impl AsrEngine for Script {
        fn transcribe(
            &self,
            _clip: &[f32],
            options: &AsrOptions,
            _cancel: &annotator_core::pipeline::CancelToken,
        ) -> annotator_core::Result<String> {
            self.options.lock().unwrap().push(options.clone());
            match self.replies.lock().unwrap().remove(0) {
                Some(text) => Ok(text.into()),
                None => Err(annotator_core::Error::Asr("offline".into())),
            }
        }
        fn name(&self) -> String {
            "script".into()
        }
    }

    #[test]
    fn emits_labelled_lines_and_one_error_per_failure_streak() {
        let asr = Script::new(vec![
            Some("rapat dimulai"),
            None,
            None,
            Some("lanjut ke agenda"),
            None,
        ]);
        let (tx, rx) = mpsc::channel();
        for i in 0..5 {
            tx.send(DraftAudio {
                start_frame: i * 16_000,
                resumed_at: None,
                pcm: vec![0.0; 16_000],
            })
            .unwrap();
        }
        drop(tx);
        let got = Mutex::new(Vec::new());
        run(
            &asr,
            Box::new(PerChunk(0.0)),
            AsrOptions::default(),
            Track::System,
            rx,
            &CancelToken::default(),
            &|m| got.lock().unwrap().push(m),
        );
        let got = got.into_inner().unwrap();
        let summary: Vec<String> = got
            .iter()
            .map(|m| match m {
                LiveMsg::Line(l) => format!("{:?} {}-{} {}", l.track, l.start, l.end, l.text),
                LiveMsg::Error(_) => "error".into(),
            })
            .collect();
        assert_eq!(
            summary,
            vec![
                "System 0-1 rapat dimulai",
                "error",
                "System 3-4 lanjut ke agenda",
                "error",
            ]
        );
    }

    #[test]
    fn a_resume_boundary_flushes_the_draft_and_missing_chunks_keep_the_wav_timeline() {
        #[derive(Default)]
        struct WaitingVad(Vec<f32>);

        impl StreamingVad for WaitingVad {
            fn push(&mut self, pcm: &[f32]) -> Vec<Utterance> {
                self.0.extend_from_slice(pcm);
                if self.0.len() >= 16_000 {
                    self.flush()
                } else {
                    Vec::new()
                }
            }

            fn flush(&mut self) -> Vec<Utterance> {
                if self.0.is_empty() {
                    return Vec::new();
                }
                vec![(0.0, std::mem::take(&mut self.0))]
            }
        }

        let asr = Script::new(vec![
            Some("before pause"),
            Some("after resume"),
            Some("after dropped audio"),
        ]);
        let (tx, rx) = mpsc::channel();
        let resume = Instant::now();
        for (start_frame, resumed_at, len) in [
            (0, None, 8_000),
            (8_000, Some(resume), 4_000),
            (16_000, Some(resume), 16_000),
        ] {
            tx.send(DraftAudio {
                start_frame,
                resumed_at,
                pcm: vec![0.25; len],
            })
            .unwrap();
        }
        drop(tx);
        let got = Mutex::new(Vec::new());
        run(
            &asr,
            Box::new(WaitingVad::default()),
            AsrOptions::default(),
            Track::Mic,
            rx,
            &CancelToken::default(),
            &|result| match result {
                LiveMsg::Line(line) => got.lock().unwrap().push((line.start, line.end, line.text)),
                LiveMsg::Error(error) => panic!("{error}"),
            },
        );
        assert_eq!(
            got.into_inner().unwrap(),
            [
                (0.0, 0.5, "before pause".into()),
                (0.5, 0.75, "after resume".into()),
                (1.0, 2.0, "after dropped audio".into()),
            ]
        );
    }

    #[test]
    fn vad_keeps_draining_audio_during_a_blocked_asr_call() {
        struct Signals {
            vad: PerChunk,
            processed: mpsc::Sender<()>,
        }
        impl StreamingVad for Signals {
            fn push(&mut self, pcm: &[f32]) -> Vec<Utterance> {
                self.processed.send(()).unwrap();
                self.vad.push(pcm)
            }

            fn flush(&mut self) -> Vec<Utterance> {
                self.vad.flush()
            }
        }

        let (tx, audio) = mpsc::channel();
        let (processed, progress) = mpsc::channel();
        for index in 0..32 {
            tx.send(DraftAudio {
                start_frame: index * 16_000,
                resumed_at: None,
                pcm: vec![0.0; 16_000],
            })
            .unwrap();
        }
        drop(tx);
        with_utterances(
            Box::new(Signals {
                vad: PerChunk(0.0),
                processed,
            }),
            audio,
            &CancelToken::default(),
            &|message| panic!("{message:?}"),
            |queued| {
                queued.recv_timeout(Duration::from_secs(2)).unwrap();
                for _ in 0..32 {
                    progress.recv_timeout(Duration::from_secs(2)).unwrap();
                }
                assert_eq!(queued.into_iter().count(), 31);
            },
        );
    }

    #[test]
    fn cancelling_a_draft_does_not_transcribe_queued_audio() {
        let asr = Script::new(vec![Some("first line"), Some("queued line")]);
        let settings = Settings {
            asr_lang: "en".into(),
            ..Settings::default()
        };
        let (tx, rx) = mpsc::sync_channel(2);
        for i in 0..2 {
            tx.try_send(DraftAudio {
                start_frame: i * 16_000,
                resumed_at: None,
                pcm: vec![0.0; 16_000],
            })
            .unwrap();
        }
        let cancel = CancelToken::default();
        run(
            &asr,
            Box::new(PerChunk(0.0)),
            settings.asr_options(),
            Track::Mic,
            rx,
            &cancel,
            &|message| {
                assert!(matches!(message, LiveMsg::Line(line) if line.text == "first line"));
                cancel.cancel();
            },
        );
        assert!(cancel.is_cancelled());
        assert_eq!(asr.replies.into_inner().unwrap(), vec![Some("queued line")]);
        let options = asr.options.into_inner().unwrap();
        assert_eq!(options.len(), 1);
        assert_eq!(options[0].lang, Lang::En);
        assert!(options[0].glossary.is_empty());
    }

    #[test]
    fn remote_live_backend_uploads_audio_and_emits_draft_line() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut request = Vec::new();
            let mut buf = [0u8; 4096];
            let mut expected = None;
            loop {
                let n = stream.read(&mut buf).unwrap();
                if n == 0 {
                    break;
                }
                request.extend_from_slice(&buf[..n]);
                if expected.is_none()
                    && let Some(pos) = request.windows(4).position(|w| w == b"\r\n\r\n")
                {
                    let headers = String::from_utf8_lossy(&request[..pos]);
                    let len = headers
                        .lines()
                        .find_map(|line| {
                            let (k, v) = line.split_once(':')?;
                            k.eq_ignore_ascii_case("content-length")
                                .then(|| v.trim().parse::<usize>().ok())
                                .flatten()
                        })
                        .unwrap_or(0);
                    expected = Some(pos + 4 + len);
                }
                if let Some(total) = expected
                    && request.len() >= total
                {
                    break;
                }
            }
            let head = String::from_utf8_lossy(&request);
            assert!(head.starts_with("POST /v1/audio/transcriptions HTTP/1.1"));
            assert!(head.contains("multipart/form-data; boundary="));
            assert!(head.contains("name=\"model\"\r\n\r\ncustom-live-stt"));
            let body = r#"{"text":"hello live draft"}"#;
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(response.as_bytes()).unwrap();
        });

        let base_url = ApiBaseUrl::parse(&format!("http://{addr}/v1")).unwrap();
        let backend = Backend::Remote {
            base_url,
            api_key: "test-key".into(),
            model_override: Some("custom-live-stt".into()),
        };
        let cache = Arc::new(EngineCache::new(Duration::ZERO));
        let lease = cache.acquire();
        let asr = backend.engine(&lease).unwrap();
        let (tx, rx) = mpsc::channel();
        tx.send(DraftAudio {
            start_frame: 0,
            resumed_at: None,
            pcm: vec![0.1; 16_000],
        })
        .unwrap();
        drop(tx);
        let got = Mutex::new(Vec::new());
        run(
            asr.as_ref(),
            Box::new(PerChunk(0.0)),
            AsrOptions::default(),
            Track::Mic,
            rx,
            &CancelToken::default(),
            &|msg| got.lock().unwrap().push(msg),
        );
        server.join().unwrap();
        assert_eq!(
            got.into_inner().unwrap(),
            vec![LiveMsg::Line(DraftLine {
                track: Track::Mic,
                start: 0.0,
                end: 1.0,
                text: "hello live draft".into(),
            })]
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore]
    fn silero_vad_with_live_speech_emits_remote_draft_line() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::process::Command;

        let store = ModelStore::new(ModelStore::default_dir()).unwrap();
        let vad_model = store
            .ready_path(config::VAD_MODEL)
            .unwrap()
            .expect("verified silero_vad.onnx must be installed");

        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("speech.wav");
        let status = Command::new("say")
            .args([
                "-o",
                wav.to_str().unwrap(),
                "--file-format=WAVE",
                "--data-format=LEI16@16000",
                "Hello team, let us review the onboarding pilot today.",
            ])
            .status()
            .unwrap();
        assert!(status.success(), "macOS say failed");

        let mut samples: Vec<f32> = hound::WavReader::open(&wav)
            .unwrap()
            .samples::<i16>()
            .map(|s| f32::from(s.unwrap()) / 32_768.0)
            .collect();
        samples.extend(std::iter::repeat_n(0.0, 16_000));

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut request = Vec::new();
            let mut buf = [0u8; 4096];
            let mut expected = None;
            loop {
                let n = stream.read(&mut buf).unwrap();
                if n == 0 {
                    break;
                }
                request.extend_from_slice(&buf[..n]);
                if expected.is_none()
                    && let Some(pos) = request.windows(4).position(|w| w == b"\r\n\r\n")
                {
                    let headers = String::from_utf8_lossy(&request[..pos]);
                    let len = headers
                        .lines()
                        .find_map(|line| {
                            let (k, v) = line.split_once(':')?;
                            k.eq_ignore_ascii_case("content-length")
                                .then(|| v.trim().parse::<usize>().ok())
                                .flatten()
                        })
                        .unwrap_or(0);
                    expected = Some(pos + 4 + len);
                }
                if let Some(total) = expected
                    && request.len() >= total
                {
                    break;
                }
            }
            let body = r#"{"text":"Hello team, let us review the onboarding pilot today."}"#;
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(response.as_bytes()).unwrap();
        });

        let config = Config {
            backend: Backend::Remote {
                base_url: ApiBaseUrl::parse(&format!("http://{addr}/v1")).unwrap(),
                api_key: "test-key".into(),
                model_override: None,
            },
            vad_model,
            options: AsrOptions::default(),
        };
        let engines = Arc::new(EngineCache::new(Duration::ZERO));
        let (tx, rx) = mpsc::channel();
        let got = Arc::new(Mutex::new(Vec::new()));
        let got_cb = Arc::clone(&got);
        let cancel = CancelToken::default();
        let handle = spawn(Track::Mic, config, engines, rx, cancel, move |msg| {
            got_cb.lock().unwrap().push(msg);
        });

        let mut frame = 0u64;
        for chunk in samples.chunks(1_600) {
            tx.send(DraftAudio {
                start_frame: frame,
                resumed_at: None,
                pcm: chunk.to_vec(),
            })
            .unwrap();
            frame += chunk.len() as u64;
        }
        drop(tx);
        handle.join().unwrap();
        server.join().unwrap();

        let messages = got.lock().unwrap().clone();
        assert!(
            messages.iter().any(|m| matches!(
                m,
                LiveMsg::Line(line) if line.text.contains("onboarding pilot")
            )),
            "expected live draft line from real Silero VAD + remote ASR, got {messages:?}"
        );
    }
}
