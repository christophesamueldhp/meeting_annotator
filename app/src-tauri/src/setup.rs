use std::cell::Cell;
use std::sync::Arc;
use std::time::{Duration, Instant};

use annotator_core::asr::AsrEngine;
use annotator_core::asr::openrouter::{OpenRouterEngine, default_final_model};
use annotator_core::config;
use annotator_core::diarize::SherpaDiarizer;
use annotator_core::models::{ModelFile, ModelStore};
use annotator_core::openrouter::{
    API_BASE_URL_ENV, ASR_MODEL_ENV, ApiBaseUrl, OPENAI_API_KEY_ENV, OPENROUTER_API_KEY_ENV,
    PROVIDER_ENV,
};
use annotator_core::vad::SileroVad;
use anyhow::{Result, bail};
use serde::Serialize;

use crate::engine_cache::{EngineLease, Onnx};
use crate::jobs::LoadedEngines;

const PROGRESS_INTERVAL: Duration = Duration::from_millis(200);

#[derive(Clone, PartialEq, Eq)]
pub enum Asr {
    Remote {
        base_url: ApiBaseUrl,
        api_key: String,
    },
    Local,
    Unavailable(String),
}

fn env_value(read_env: &impl Fn(&str) -> Option<String>, name: &str) -> Option<String> {
    read_env(name)
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

impl Asr {
    pub(crate) fn from_env() -> Self {
        Self::from_reader(|name| std::env::var(name).ok())
    }

    pub(crate) fn from_reader(read_env: impl Fn(&str) -> Option<String>) -> Self {
        if let Some(provider) = env_value(&read_env, PROVIDER_ENV) {
            return match provider.to_ascii_lowercase().as_str() {
                "local" => Self::Local,
                "openai" => match env_value(&read_env, OPENAI_API_KEY_ENV) {
                    Some(api_key) => Self::Remote {
                        base_url: ApiBaseUrl::openai(),
                        api_key,
                    },
                    None => {
                        Self::Unavailable("OPENAI_API_KEY is not set (see .env.example)".into())
                    }
                },
                "openrouter" => match env_value(&read_env, OPENROUTER_API_KEY_ENV) {
                    Some(api_key) => Self::Remote {
                        base_url: ApiBaseUrl::default(),
                        api_key,
                    },
                    None => {
                        Self::Unavailable("OPENROUTER_API_KEY is not set (see .env.example)".into())
                    }
                },
                other => Self::Unavailable(format!(
                    "Unknown {PROVIDER_ENV} '{other}' (use openai, openrouter, or local)."
                )),
            };
        }
        if let Some(url) = env_value(&read_env, API_BASE_URL_ENV) {
            let base_url = match ApiBaseUrl::parse(&url) {
                Ok(url) => url,
                Err(e) => return Self::Unavailable(e.to_string()),
            };
            let api_key = env_value(&read_env, base_url.key_env()).unwrap_or_default();
            if (base_url.is_openai() || base_url.is_openrouter()) && api_key.is_empty() {
                return Self::Unavailable(format!(
                    "{} is not set (see .env.example)",
                    base_url.key_env()
                ));
            }
            return Self::Remote { base_url, api_key };
        }
        if let Some(api_key) = env_value(&read_env, OPENAI_API_KEY_ENV) {
            return Self::Remote {
                base_url: ApiBaseUrl::openai(),
                api_key,
            };
        }
        if let Some(api_key) = env_value(&read_env, OPENROUTER_API_KEY_ENV) {
            return Self::Remote {
                base_url: ApiBaseUrl::default(),
                api_key,
            };
        }
        Self::Local
    }
}

pub(crate) fn remote_asr_model(base_url: &ApiBaseUrl, live: bool) -> String {
    if let Ok(model) = std::env::var(ASR_MODEL_ENV) {
        let model = model.trim();
        if !model.is_empty() {
            return model.to_owned();
        }
    }
    if live {
        annotator_core::asr::openrouter::default_live_model(base_url).into()
    } else {
        default_final_model(base_url).into()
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
    if matches!(asr, Asr::Unavailable(_)) {
        return Vec::new();
    }
    let mut keys = Vec::new();
    if let Asr::Local = asr {
        keys.push(config::default_final_model());
    }
    keys.extend([
        config::VAD_MODEL,
        config::SEGMENTATION_MODEL,
        config::EMBEDDING_MODEL,
    ]);
    keys.into_iter()
        .map(|key| ModelStore::find(key).expect("registered model"))
        .collect()
}

fn label(key: &str) -> &'static str {
    match key {
        config::VAD_MODEL => "Voice detection",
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

pub fn download_missing(
    store: &ModelStore,
    asr: &Asr,
    cancel: &annotator_core::pipeline::CancelToken,
    on_progress: &dyn Fn(DownloadProgress),
) -> Result<()> {
    for m in required(asr) {
        if cancel.is_cancelled() {
            return Err(annotator_core::Error::Cancelled.into());
        }
        if store.is_ready(m) {
            continue;
        }
        let last: Cell<Option<Instant>> = Cell::new(None);
        store.ensure_with_progress_cancel(m, cancel, &|done, total| {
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

pub(crate) fn load_engines(
    store: &ModelStore,
    asr: &Asr,
    lease: &EngineLease,
) -> Result<LoadedEngines> {
    if !missing(store, asr).is_empty() {
        bail!("Speech models are missing. Download them in Settings.");
    }
    let (engine, concurrency) = load_asr(store, asr, lease)?;
    let onnx = lease.onnx(|| {
        Ok(Onnx {
            diarizer: Arc::new(SherpaDiarizer::from_store(store)?),
            vad: Arc::new(SileroVad::new(&store.path(config::VAD_MODEL)?)?),
        })
    })?;
    Ok(LoadedEngines {
        asr: engine,
        concurrency,
        diarizer: onnx.diarizer.clone(),
        vad: onnx.vad.clone(),
    })
}

pub(crate) fn load_asr(
    store: &ModelStore,
    asr: &Asr,
    lease: &EngineLease,
) -> Result<(Arc<dyn AsrEngine>, usize)> {
    Ok(match asr {
        Asr::Remote { base_url, api_key } => {
            let model = remote_asr_model(base_url, false);
            (
                Arc::new(OpenRouterEngine::for_endpoint(&model, base_url, api_key)?),
                config::OPENROUTER_CONCURRENCY,
            )
        }
        Asr::Local => {
            let key = config::default_final_model();
            let Some(path) = store.ready_path(key)? else {
                bail!("Speech models are missing. Download them in Settings.");
            };
            (lease.whisper(key, &path)?, 1)
        }
        Asr::Unavailable(error) => bail!("{error}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn openai() -> Asr {
        Asr::Remote {
            base_url: ApiBaseUrl::openai(),
            api_key: "sk-test".into(),
        }
    }

    fn openrouter() -> Asr {
        Asr::Remote {
            base_url: ApiBaseUrl::default(),
            api_key: "test-key".into(),
        }
    }

    #[test]
    fn asr_defaults_to_openai_then_openrouter_then_local() {
        assert!(matches!(Asr::from_reader(|_| None), Asr::Local));
        assert!(matches!(
            Asr::from_reader(|name| match name {
                "OPENAI_API_KEY" => Some(" sk-live ".into()),
                "OPENROUTER_API_KEY" => Some("or-key".into()),
                _ => None,
            }),
            Asr::Remote { base_url, api_key } if base_url.is_openai() && api_key == "sk-live"
        ));
        assert!(matches!(
            Asr::from_reader(|name| match name {
                "OPENROUTER_API_KEY" => Some(" or-key ".into()),
                _ => None,
            }),
            Asr::Remote { base_url, api_key } if base_url.is_openrouter() && api_key == "or-key"
        ));
    }

    #[test]
    fn provider_env_selects_between_openai_openrouter_and_local() {
        assert!(matches!(
            Asr::from_reader(|name| match name {
                "ANNOTATOR_PROVIDER" => Some("openrouter".into()),
                "OPENAI_API_KEY" => Some("sk-live".into()),
                "OPENROUTER_API_KEY" => Some("or-key".into()),
                _ => None,
            }),
            Asr::Remote { base_url, api_key } if base_url.is_openrouter() && api_key == "or-key"
        ));
        assert!(matches!(
            Asr::from_reader(|name| match name {
                "ANNOTATOR_PROVIDER" => Some("local".into()),
                "OPENAI_API_KEY" => Some("sk-live".into()),
                _ => None,
            }),
            Asr::Local
        ));
        assert!(matches!(
            Asr::from_reader(|name| match name {
                "ANNOTATOR_PROVIDER" => Some("openai".into()),
                _ => None,
            }),
            Asr::Unavailable(message) if message.contains("OPENAI_API_KEY")
        ));
    }

    #[test]
    fn custom_env_base_url_works_with_or_without_an_api_key() {
        let env = "https://environment.internal/v1";
        assert!(matches!(
            Asr::from_reader(|name| match name {
                "ANNOTATOR_API_BASE_URL" => Some(env.into()),
                _ => None,
            }),
            Asr::Remote { base_url, api_key } if base_url.as_str() == env && api_key.is_empty()
        ));
        assert!(matches!(
            Asr::from_reader(|name| match name {
                "ANNOTATOR_API_BASE_URL" => Some("invalid".into()),
                _ => None,
            }),
            Asr::Unavailable(_)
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
    fn changing_api_endpoint_and_key_reuses_offline_models_until_idle() {
        let dir = tempfile::tempdir().unwrap();
        let store = ModelStore::new(dir.path()).unwrap();
        for key in [
            config::VAD_MODEL,
            config::SEGMENTATION_MODEL,
            config::EMBEDDING_MODEL,
        ] {
            let model = ModelStore::find(key).unwrap();
            std::fs::write(dir.path().join(model.file), []).unwrap();
            std::fs::write(
                dir.path().join(format!("{}.verified", model.file)),
                model.sha256,
            )
            .unwrap();
        }
        let cache = Arc::new(crate::engine_cache::EngineCache::new(
            Duration::from_millis(30),
        ));
        let lease = cache.acquire();
        let first = load_engines(&store, &openai(), &lease).unwrap();
        let next = Asr::Remote {
            base_url: ApiBaseUrl::default(),
            api_key: "another-test-key".into(),
        };
        let second = load_engines(&store, &next, &lease).unwrap();
        assert!(!Arc::ptr_eq(&first.asr, &second.asr));
        assert!(Arc::ptr_eq(&first.vad, &second.vad));
        assert!(Arc::ptr_eq(&first.diarizer, &second.diarizer));
        let vad = Arc::downgrade(&first.vad);
        let diarizer = Arc::downgrade(&first.diarizer);
        drop((first, second, lease));

        let deadline = Instant::now() + Duration::from_secs(5);
        while vad.strong_count() > 0 || diarizer.strong_count() > 0 {
            assert!(Instant::now() < deadline, "idle timer did not evict ONNX");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn load_engines_errors_without_downloading_when_models_are_missing() {
        let dir = tempfile::tempdir().unwrap();
        let store = ModelStore::new(dir.path()).unwrap();
        let cache = Arc::new(crate::engine_cache::EngineCache::new(Duration::ZERO));
        let lease = cache.acquire();
        for asr in [Asr::Local, openrouter()] {
            let err = match load_engines(&store, &asr, &lease) {
                Err(e) => e,
                Ok(_) => panic!("expected an error"),
            };
            assert_eq!(
                err.to_string(),
                "Speech models are missing. Download them in Settings."
            );
        }
    }
}
