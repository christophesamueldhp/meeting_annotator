use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use annotator_core::asr::openrouter::{LIVE_MODEL, OpenRouterEngine};
use annotator_core::asr::whisper::WhisperEngine;
use annotator_core::asr::{AsrEngine, AsrOptions};
use annotator_core::audio::SAMPLE_RATE;
use annotator_core::config;
use annotator_core::live::{LiveEvent, LiveSession};
use annotator_core::models::ModelStore;
use annotator_core::openrouter::ApiBaseUrl;
use annotator_core::pipeline::CancelToken;
use annotator_core::vad::{SileroStream, StreamingVad};
use serde::Serialize;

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
    },
    Local(Arc<LocalModel>),
}

struct LocalModel {
    key: &'static str,
    path: PathBuf,
    engine: OnceLock<Result<Arc<dyn AsrEngine>, String>>,
}

impl Backend {
    fn select(asr: &Asr, store: &ModelStore, local_live_draft: bool) -> Option<Self> {
        match asr {
            Asr::Remote {
                base_url, api_key, ..
            } => Some(Self::Remote {
                base_url: base_url.clone(),
                api_key: api_key.clone(),
            }),
            Asr::Local if local_live_draft => [config::LIVE_MODEL, config::default_final_model()]
                .into_iter()
                .find_map(|key| store.ready_path(key).ok().flatten().map(|path| (key, path)))
                .map(|(key, path)| {
                    Self::Local(Arc::new(LocalModel {
                        key,
                        path,
                        engine: OnceLock::new(),
                    }))
                }),
            Asr::Local | Asr::Unavailable(_) => None,
        }
    }

    fn engine(&self) -> Result<Arc<dyn AsrEngine>, String> {
        match self {
            Self::Remote { base_url, api_key } => {
                let asr = OpenRouterEngine::for_endpoint(LIVE_MODEL, base_url, api_key)
                    .map_err(|e| e.to_string())?;
                Ok(Arc::new(asr.with_backoff(Duration::ZERO)))
            }
            Self::Local(model) => model
                .engine
                .get_or_init(|| {
                    let asr =
                        WhisperEngine::load(&model.path, model.key, config::default_threads())
                            .map_err(|e| e.to_string())?;
                    Ok(Arc::new(asr))
                })
                .clone(),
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

fn run(
    asr: &dyn AsrEngine,
    vad: Box<dyn StreamingVad>,
    options: AsrOptions,
    track: Track,
    audio: Receiver<DraftAudio>,
    cancel: &CancelToken,
    emit: &dyn Fn(LiveMsg),
) {
    let mut session = LiveSession::new(asr, vad, options).with_cancel(cancel.clone());
    let mut failing = false;
    let seconds = |frames: u64| frames as f64 / f64::from(SAMPLE_RATE);
    let mut publish = |results: Vec<annotator_core::Result<LiveEvent>>, base, end| {
        for result in results {
            if cancel.is_cancelled() {
                return;
            }
            match result {
                Ok(e) => {
                    failing = false;
                    emit(LiveMsg::Line(DraftLine {
                        track,
                        start: seconds(base) + e.start,
                        end: (seconds(base) + e.end).min(seconds(end)),
                        text: e.text,
                    }));
                }
                Err(e) => {
                    if !failing {
                        emit(LiveMsg::Error(e.to_string()));
                    }
                    failing = true;
                }
            }
        }
    };
    let mut base = 0;
    let mut next_frame = 0;
    let mut resumed_at = None;
    while !cancel.is_cancelled() {
        let chunk = match audio.recv_timeout(Duration::from_millis(100)) {
            Ok(chunk) => chunk,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        };
        if chunk.start_frame != next_frame || chunk.resumed_at != resumed_at {
            publish(session.flush(), base, next_frame);
            base = chunk.start_frame;
            resumed_at = chunk.resumed_at;
        }
        next_frame = chunk.start_frame + chunk.pcm.len() as u64;
        publish(session.push(&chunk.pcm), base, next_frame);
    }
}

pub(crate) fn spawn(
    track: Track,
    config: Config,
    audio: Receiver<DraftAudio>,
    cancel: CancelToken,
    emit: impl Fn(LiveMsg) + Send + 'static,
) -> JoinHandle<()> {
    thread::spawn(move || {
        if cancel.is_cancelled() {
            return;
        }
        let engines = config.backend.engine().and_then(|asr| {
            SileroStream::for_live_draft(&config.vad_model)
                .map(|vad| (asr, vad))
                .map_err(|e| e.to_string())
        });
        match engines {
            Ok((asr, vad)) => run(
                asr.as_ref(),
                Box::new(vad),
                config.options,
                track,
                audio,
                &cancel,
                &emit,
            ),
            Err(e) => {
                if !cancel.is_cancelled() {
                    emit(LiveMsg::Error(e));
                }
            }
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
    fn cancelling_a_draft_does_not_transcribe_queued_audio() {
        let asr = Script::new(vec![Some("first line"), Some("queued line")]);
        let settings = Settings {
            asr_lang: "en".into(),
            glossary: vec!["Budi".into()],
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
        assert_eq!(options[0].glossary, ["Budi"]);
    }
}
