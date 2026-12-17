use std::path::PathBuf;
use std::process::Command;
use std::time::Instant;

use annotator_core::asr::{AsrEngine, AsrOptions};
use annotator_core::audio;
use annotator_core::diarize::SherpaDiarizer;
use annotator_core::models::ModelStore;
use annotator_core::pipeline::{self, CancelToken, Engines, Event, Inputs, Options};
use annotator_core::vad::SileroVad;

struct Fingerprint;
impl AsrEngine for Fingerprint {
    fn transcribe(
        &self,
        clip: &[f32],
        _opts: &AsrOptions,
        _cancel: &CancelToken,
    ) -> annotator_core::Result<String> {
        let sum: f64 = clip.iter().map(|&s| s as f64).sum();
        Ok(format!("{} samples, sum {sum:.4}", clip.len()))
    }
    fn name(&self) -> String {
        "fingerprint".into()
    }
}

fn rss_mb() -> String {
    let pid = std::process::id().to_string();
    Command::new("ps")
        .args(["-o", "rss=", "-p", &pid])
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
        .map_or("?".into(), |kb| format!("{}", kb / 1024))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--loop") {
        if args.len() < 4 {
            eprintln!("usage: final_pass --loop <input> <output> <seconds>");
            std::process::exit(2);
        }
        let pcm = audio::load_16k(&PathBuf::from(&args[1])).unwrap();
        let seconds: usize = args[3].parse().unwrap();
        let out: Vec<f32> = pcm.iter().copied().cycle().take(seconds * 16_000).collect();
        std::fs::write(&args[2], audio::wav_bytes_16k(&out)).unwrap();
        return;
    }
    if args.is_empty() {
        eprintln!("usage: final_pass <main-audio> [system-audio]");
        std::process::exit(2);
    }
    let store = ModelStore::new(ModelStore::default_dir()).unwrap();
    let vad = SileroVad::new(&store.path("silero-vad").unwrap()).unwrap();
    let diarizer = SherpaDiarizer::new(
        &store.path("pyannote-seg-3.0").unwrap(),
        &store.path("campplus-zh-en").unwrap(),
        4,
        0.9,
        5.0,
    );
    let engines = Engines {
        asr: &Fingerprint,
        diarizer: &diarizer,
        vad: &vad,
    };
    let inputs = Inputs {
        main: PathBuf::from(&args[0]),
        system: args.get(1).map(PathBuf::from),
    };
    let start = Instant::now();
    let on_event = |e: Event| {
        if let Event::Stage(stage) = e {
            eprintln!(
                "{:>7.1} s  {stage:<10} rss {} MB",
                start.elapsed().as_secs_f64(),
                rss_mb()
            );
        }
    };
    let t = pipeline::run(
        &inputs,
        &engines,
        &Options::default(),
        &CancelToken::default(),
        &on_event,
    )
    .unwrap();
    eprintln!(
        "{:>7.1} s  done       rss {} MB",
        start.elapsed().as_secs_f64(),
        rss_mb()
    );
    println!("{}", t.to_json());
}
