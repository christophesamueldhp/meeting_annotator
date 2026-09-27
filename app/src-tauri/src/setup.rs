//! First-run model setup and loading the final-pass engines.

use std::cell::Cell;
use std::time::{Duration, Instant};

use annotator_core::asr::AsrEngine;
use annotator_core::asr::openrouter::{ALLOWED_MODELS, OpenRouterEngine};
use annotator_core::asr::whisper::WhisperEngine;
use annotator_core::config;
use annotator_core::diarize::SherpaDiarizer;
use annotator_core::models::{ModelFile, ModelStore};
use annotator_core::vad::SileroVad;
use anyhow::{Result, bail};
use serde::Serialize;

use crate::jobs::LoadedEngines;

const PROGRESS_INTERVAL: Duration = Duration::from_millis(200);

/// Where speech recognition runs; chosen once at startup. No `Debug`, so the key is never printed.
#[derive(Clone)]
pub enum Asr {
    OpenRouter { api_key: String },
    Local,
}

impl Asr {
    pub fn from_env() -> Self {
        Self::from_key(std::env::var("OPENROUTER_API_KEY").ok().as_deref())
    }

    fn from_key(key: Option<&str>) -> Self {
        match key.map(str::trim) {
            Some(k) if !k.is_empty() => Self::OpenRouter {
                api_key: k.to_string(),
            },
            _ => Self::Local,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MissingModel {
    pub key: String,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DownloadProgress {
    pub key: String,
    pub label: String,
    pub done: u64,
    pub total: Option<u64>,
}

fn required(asr: &Asr) -> Vec<&'static ModelFile> {
    let mut keys = Vec::new();
    if let Asr::Local = asr {
        keys.push(config::default_final_model());
    }
    keys.extend(["silero-vad", "pyannote-seg-3.0", "campplus-zh-en"]);
    keys.into_iter()
        .map(|key| ModelStore::find(key).expect("registered model"))
        .collect()
}

fn label(key: &str) -> &'static str {
    match key {
        "silero-vad" => "Voice detection",
        k if k.starts_with("whisper") => "Speech recognition",
        _ => "Speaker separation",
    }
}

pub fn missing(store: &ModelStore, asr: &Asr) -> Vec<MissingModel> {
    required(asr)
        .into_iter()
        .filter(|m| !store.is_ready(m))
        .map(|m| MissingModel {
            key: m.key.to_string(),
            label: label(m.key).to_string(),
        })
        .collect()
}

/// Downloads the missing models one by one; progress is throttled per file.
pub fn download_missing(
    store: &ModelStore,
    asr: &Asr,
    on_progress: &dyn Fn(DownloadProgress),
) -> Result<()> {
    for m in required(asr) {
        if store.is_ready(m) {
            continue;
        }
        let last: Cell<Option<Instant>> = Cell::new(None);
        store.ensure_with_progress(m, &|done, total| {
            if total == Some(done) || last.get().is_none_or(|t| t.elapsed() >= PROGRESS_INTERVAL) {
                last.set(Some(Instant::now()));
                on_progress(DownloadProgress {
                    key: m.key.to_string(),
                    label: label(m.key).to_string(),
                    done,
                    total,
                });
            }
        })?;
    }
    Ok(())
}

/// The final-pass engines with the default models (the same wiring as the CLI).
pub fn load_engines(store: &ModelStore, asr: &Asr) -> Result<LoadedEngines> {
    if !missing(store, asr).is_empty() {
        bail!("Speech models are missing. Quit and reopen the app to download them.");
    }
    let threads = config::default_threads();
    // Concurrency matches the CLI defaults; local Whisper serializes anyway.
    let (engine, concurrency): (Box<dyn AsrEngine>, usize) = match asr {
        Asr::OpenRouter { api_key } => (
            Box::new(OpenRouterEngine::new(ALLOWED_MODELS[0], api_key)?),
            4,
        ),
        Asr::Local => {
            let key = config::default_final_model();
            (
                Box::new(WhisperEngine::load(&store.path(key)?, key, threads)?),
                1,
            )
        }
    };
    Ok(LoadedEngines {
        asr: engine,
        concurrency,
        diarizer: Box::new(SherpaDiarizer::new(
            &store.path("pyannote-seg-3.0")?,
            &store.path("campplus-zh-en")?,
            threads,
            config::DIAR_THRESHOLD,
            config::MIN_CLUSTER_SECONDS,
        )),
        vad: Box::new(SileroVad::new(&store.path("silero-vad")?)?),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn openrouter() -> Asr {
        Asr::OpenRouter {
            api_key: "test-key".into(),
        }
    }

    #[test]
    fn asr_uses_openrouter_only_with_a_non_empty_key() {
        assert!(matches!(Asr::from_key(None), Asr::Local));
        assert!(matches!(Asr::from_key(Some("")), Asr::Local));
        assert!(matches!(Asr::from_key(Some("  ")), Asr::Local));
        assert!(matches!(
            Asr::from_key(Some(" k ")),
            Asr::OpenRouter { api_key } if api_key == "k"
        ));
    }

    #[test]
    fn empty_store_misses_all_required_models() {
        let dir = tempfile::tempdir().unwrap();
        let store = ModelStore::new(dir.path()).unwrap();
        let missing = missing(&store, &Asr::Local);
        let keys: Vec<_> = missing.iter().map(|m| m.key.as_str()).collect();
        assert_eq!(
            keys,
            [
                config::default_final_model(),
                "silero-vad",
                "pyannote-seg-3.0",
                "campplus-zh-en"
            ]
        );
        assert_eq!(missing[0].label, "Speech recognition");
        assert_eq!(missing[1].label, "Voice detection");
        assert_eq!(missing[2].label, "Speaker separation");
    }

    #[test]
    fn openrouter_needs_only_the_local_vad_and_diarization_models() {
        let dir = tempfile::tempdir().unwrap();
        let store = ModelStore::new(dir.path()).unwrap();
        let missing = missing(&store, &openrouter());
        let keys: Vec<_> = missing.iter().map(|m| m.key.as_str()).collect();
        assert_eq!(keys, ["silero-vad", "pyannote-seg-3.0", "campplus-zh-en"]);
        assert_eq!(missing[0].label, "Voice detection");
        assert_eq!(missing[1].label, "Speaker separation");
    }

    #[test]
    fn verified_models_are_not_missing() {
        let dir = tempfile::tempdir().unwrap();
        let vad = ModelStore::find("silero-vad").unwrap();
        std::fs::write(dir.path().join(vad.file), b"x").unwrap();
        std::fs::write(
            dir.path().join(format!("{}.verified", vad.file)),
            vad.sha256,
        )
        .unwrap();
        let store = ModelStore::new(dir.path()).unwrap();
        let local = missing(&store, &Asr::Local);
        assert!(local.iter().all(|m| m.key != "silero-vad"));
        assert_eq!(local.len(), 3);
        assert_eq!(missing(&store, &openrouter()).len(), 2);
    }

    #[test]
    fn load_engines_errors_without_downloading_when_models_are_missing() {
        let dir = tempfile::tempdir().unwrap();
        let store = ModelStore::new(dir.path()).unwrap();
        for asr in [Asr::Local, openrouter()] {
            let err = match load_engines(&store, &asr) {
                Err(e) => e,
                Ok(_) => panic!("expected an error"),
            };
            assert_eq!(
                err.to_string(),
                "Speech models are missing. Quit and reopen the app to download them."
            );
        }
    }
}
