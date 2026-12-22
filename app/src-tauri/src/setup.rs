use std::cell::Cell;
use std::sync::Arc;
use std::time::{Duration, Instant};

use annotator_core::asr::AsrEngine;
use annotator_core::asr::openrouter::{OpenRouterEngine, default_final_model};
use annotator_core::config;
use annotator_core::diarize::SherpaDiarizer;
use annotator_core::models::{ModelFile, ModelStore};
use annotator_core::openrouter::{
    ANNOTATOR_API_KEY_ENV, API_BASE_URL_ENV, ASR_MODEL_ENV, ApiBaseUrl, OPENAI_API_KEY_ENV,
    OPENROUTER_API_KEY_ENV, PROVIDER_ENV,
};
use annotator_core::vad::SileroVad;
use anyhow::{Result, bail};
use serde::Serialize;

use crate::engine_cache::{EngineLease, Onnx};
use crate::jobs::LoadedEngines;
use crate::settings::{AsrProvider, Settings};

const PROGRESS_INTERVAL: Duration = Duration::from_millis(200);

#[derive(Clone, PartialEq, Eq)]
pub enum Asr {
    Remote {
        base_url: ApiBaseUrl,
        api_key: String,
        model_override: Option<String>,
    },
    Local,
    Unavailable(String),
}

pub(crate) fn clean_str(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

pub(crate) fn env_value(read_env: &impl Fn(&str) -> Option<String>, name: &str) -> Option<String> {
    read_env(name).as_deref().and_then(|v| clean_str(Some(v)))
}

pub(crate) fn openai_api_key(
    settings: &Settings,
    read_env: &impl Fn(&str) -> Option<String>,
) -> Option<String> {
    clean_str(settings.openai_api_key.as_deref())
        .or_else(|| env_value(read_env, OPENAI_API_KEY_ENV))
}

pub(crate) fn openrouter_api_key(
    settings: &Settings,
    read_env: &impl Fn(&str) -> Option<String>,
) -> Option<String> {
    clean_str(settings.openrouter_api_key.as_deref())
        .or_else(|| env_value(read_env, OPENROUTER_API_KEY_ENV))
}

pub(crate) fn custom_api_key(
    settings: &Settings,
    read_env: &impl Fn(&str) -> Option<String>,
) -> Option<String> {
    clean_str(settings.custom_api_key.as_deref())
        .or_else(|| env_value(read_env, ANNOTATOR_API_KEY_ENV))
}

pub(crate) fn custom_base_url(
    settings: &Settings,
    read_env: &impl Fn(&str) -> Option<String>,
) -> Option<String> {
    clean_str(settings.custom_base_url.as_deref()).or_else(|| env_value(read_env, API_BASE_URL_ENV))
}

pub(crate) fn api_key_for_url(
    base_url: &ApiBaseUrl,
    settings: &Settings,
    read_env: &impl Fn(&str) -> Option<String>,
) -> String {
    if base_url.is_openai() {
        openai_api_key(settings, read_env)
            .or_else(|| custom_api_key(settings, read_env))
            .unwrap_or_default()
    } else if base_url.is_openrouter() {
        openrouter_api_key(settings, read_env)
            .or_else(|| custom_api_key(settings, read_env))
            .unwrap_or_default()
    } else {
        custom_api_key(settings, read_env).unwrap_or_default()
    }
}

fn resolve_custom_asr(
    url: &str,
    settings: &Settings,
    read_env: &impl Fn(&str) -> Option<String>,
    model_override: Option<String>,
) -> Asr {
    let base_url = match ApiBaseUrl::parse(url) {
        Ok(url) => url,
        Err(e) => return Asr::Unavailable(e.to_string()),
    };
    let api_key = api_key_for_url(&base_url, settings, read_env);
    if (base_url.is_openai() || base_url.is_openrouter()) && api_key.is_empty() {
        return Asr::Unavailable(format!(
            "{} is not set. Add it in Settings or .env.",
            base_url.key_env()
        ));
    }
    Asr::Remote {
        base_url,
        api_key,
        model_override,
    }
}

impl Asr {
    pub(crate) fn from_settings(settings: &Settings) -> Self {
        Self::from_settings_with_env(settings, |name| std::env::var(name).ok())
    }

    pub(crate) fn from_settings_with_env(
        settings: &Settings,
        read_env: impl Fn(&str) -> Option<String>,
    ) -> Self {
        let model_override = clean_str(settings.asr_model.as_deref())
            .or_else(|| env_value(&read_env, ASR_MODEL_ENV));

        match settings.asr_provider {
            AsrProvider::Local => Self::Local,
            AsrProvider::Openai => match openai_api_key(settings, &read_env) {
                Some(api_key) => Self::Remote {
                    base_url: ApiBaseUrl::openai(),
                    api_key,
                    model_override,
                },
                None => Self::Unavailable(
                    "OPENAI_API_KEY is not set. Add it in Settings or .env.".into(),
                ),
            },
            AsrProvider::Openrouter => match openrouter_api_key(settings, &read_env) {
                Some(api_key) => Self::Remote {
                    base_url: ApiBaseUrl::default(),
                    api_key,
                    model_override,
                },
                None => Self::Unavailable(
                    "OPENROUTER_API_KEY is not set. Add it in Settings or .env.".into(),
                ),
            },
            AsrProvider::Custom => match custom_base_url(settings, &read_env) {
                Some(url) => resolve_custom_asr(&url, settings, &read_env, model_override),
                None => Self::Unavailable(
                    "Custom API base URL is not set. Add it in Settings or set ANNOTATOR_API_BASE_URL."
                        .into(),
                ),
            },
            AsrProvider::Auto => {
                if let Some(provider) = env_value(&read_env, PROVIDER_ENV) {
                    return match provider.to_ascii_lowercase().as_str() {
                        "local" => Self::Local,
                        "openai" => match openai_api_key(settings, &read_env) {
                            Some(api_key) => Self::Remote {
                                base_url: ApiBaseUrl::openai(),
                                api_key,
                                model_override,
                            },
                            None => Self::Unavailable(
                                "OPENAI_API_KEY is not set. Add it in Settings or .env.".into(),
                            ),
                        },
                        "openrouter" => match openrouter_api_key(settings, &read_env) {
                            Some(api_key) => Self::Remote {
                                base_url: ApiBaseUrl::default(),
                                api_key,
                                model_override,
                            },
                            None => Self::Unavailable(
                                "OPENROUTER_API_KEY is not set. Add it in Settings or .env.".into(),
                            ),
                        },
                        "custom" => match custom_base_url(settings, &read_env) {
                            Some(url) => {
                                resolve_custom_asr(&url, settings, &read_env, model_override)
                            }
                            None => Self::Unavailable(
                                "Custom API base URL is not set. Add it in Settings or set ANNOTATOR_API_BASE_URL."
                                    .into(),
                            ),
                        },
                        other => Self::Unavailable(format!(
                            "Unknown {PROVIDER_ENV} '{other}' (use openai, openrouter, custom, or local)."
                        )),
                    };
                }
                if let Some(url) = custom_base_url(settings, &read_env) {
                    return resolve_custom_asr(&url, settings, &read_env, model_override);
                }
                if let Some(api_key) = openai_api_key(settings, &read_env) {
                    return Self::Remote {
                        base_url: ApiBaseUrl::openai(),
                        api_key,
                        model_override,
                    };
                }
                if let Some(api_key) = openrouter_api_key(settings, &read_env) {
                    return Self::Remote {
                        base_url: ApiBaseUrl::default(),
                        api_key,
                        model_override,
                    };
                }
                Self::Local
            }
        }
    }
}

pub(crate) fn remote_asr_model(
    base_url: &ApiBaseUrl,
    model_override: Option<&str>,
    live: bool,
) -> String {
    if let Some(model) = clean_str(model_override) {
        return model;
    }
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
        Asr::Remote {
            base_url,
            api_key,
            model_override,
        } => {
            let model = remote_asr_model(base_url, model_override.as_deref(), false);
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
            model_override: None,
        }
    }

    fn openrouter() -> Asr {
        Asr::Remote {
            base_url: ApiBaseUrl::default(),
            api_key: "test-key".into(),
            model_override: None,
        }
    }

    #[test]
    fn asr_auto_defaults_to_openai_then_openrouter_then_local() {
        let defaults = Settings::default();
        assert!(matches!(
            Asr::from_settings_with_env(&defaults, |_| None),
            Asr::Local
        ));
        assert!(matches!(
            Asr::from_settings_with_env(&defaults, |name| match name {
                "OPENAI_API_KEY" => Some(" sk-live ".into()),
                "OPENROUTER_API_KEY" => Some("or-key".into()),
                _ => None,
            }),
            Asr::Remote {
                base_url,
                api_key,
                model_override: None
            } if base_url.is_openai() && api_key == "sk-live"
        ));
        assert!(matches!(
            Asr::from_settings_with_env(&defaults, |name| match name {
                "OPENROUTER_API_KEY" => Some(" or-key ".into()),
                _ => None,
            }),
            Asr::Remote {
                base_url,
                api_key,
                model_override: None
            } if base_url.is_openrouter() && api_key == "or-key"
        ));
    }

    #[test]
    fn provider_env_selects_between_openai_openrouter_custom_and_local() {
        let defaults = Settings::default();
        assert!(matches!(
            Asr::from_settings_with_env(&defaults, |name| match name {
                "ANNOTATOR_PROVIDER" => Some("openrouter".into()),
                "OPENAI_API_KEY" => Some("sk-live".into()),
                "OPENROUTER_API_KEY" => Some("or-key".into()),
                _ => None,
            }),
            Asr::Remote { base_url, api_key, .. } if base_url.is_openrouter() && api_key == "or-key"
        ));
        assert!(matches!(
            Asr::from_settings_with_env(&defaults, |name| match name {
                "ANNOTATOR_PROVIDER" => Some("local".into()),
                "OPENAI_API_KEY" => Some("sk-live".into()),
                _ => None,
            }),
            Asr::Local
        ));
        assert!(matches!(
            Asr::from_settings_with_env(&defaults, |name| match name {
                "ANNOTATOR_PROVIDER" => Some("openai".into()),
                _ => None,
            }),
            Asr::Unavailable(message) if message.contains("OPENAI_API_KEY")
        ));
        assert!(matches!(
            Asr::from_settings_with_env(&defaults, |name| match name {
                "ANNOTATOR_PROVIDER" => Some("custom".into()),
                "ANNOTATOR_API_BASE_URL" => Some("http://localhost:8000/v1".into()),
                _ => None,
            }),
            Asr::Remote { base_url, api_key, .. }
                if base_url.as_str() == "http://localhost:8000/v1" && api_key.is_empty()
        ));
    }

    #[test]
    fn settings_provider_and_keys_override_environment_values() {
        let env = |name: &str| match name {
            "ANNOTATOR_PROVIDER" => Some("local".into()),
            "OPENAI_API_KEY" => Some("sk-env".into()),
            "OPENROUTER_API_KEY" => Some("or-env".into()),
            "ANNOTATOR_API_BASE_URL" => Some("http://localhost:8000/v1".into()),
            "ANNOTATOR_API_KEY" => Some("custom-env".into()),
            "ANNOTATOR_ASR_MODEL" => Some("env-model".into()),
            _ => None,
        };

        let explicit_local = Settings {
            asr_provider: AsrProvider::Local,
            openai_api_key: Some("sk-settings".into()),
            ..Settings::default()
        };
        assert!(matches!(
            Asr::from_settings_with_env(&explicit_local, env),
            Asr::Local
        ));

        let explicit_openai = Settings {
            asr_provider: AsrProvider::Openai,
            openai_api_key: Some("sk-settings".into()),
            asr_model: Some("gpt-4o-transcribe".into()),
            ..Settings::default()
        };
        assert!(matches!(
            Asr::from_settings_with_env(&explicit_openai, env),
            Asr::Remote {
                base_url,
                api_key,
                model_override
            } if base_url.is_openai()
                && api_key == "sk-settings"
                && model_override.as_deref() == Some("gpt-4o-transcribe")
        ));

        let explicit_openrouter = Settings {
            asr_provider: AsrProvider::Openrouter,
            ..Settings::default()
        };
        assert!(matches!(
            Asr::from_settings_with_env(&explicit_openrouter, env),
            Asr::Remote {
                base_url,
                api_key,
                model_override
            } if base_url.is_openrouter()
                && api_key == "or-env"
                && model_override.as_deref() == Some("env-model")
        ));

        let explicit_custom = Settings {
            asr_provider: AsrProvider::Custom,
            custom_base_url: Some("https://stt.internal/v1".into()),
            custom_api_key: Some("custom-settings".into()),
            ..Settings::default()
        };
        assert!(matches!(
            Asr::from_settings_with_env(&explicit_custom, env),
            Asr::Remote {
                base_url,
                api_key,
                model_override
            } if base_url.as_str() == "https://stt.internal/v1"
                && api_key == "custom-settings"
                && model_override.as_deref() == Some("env-model")
        ));

        let missing_custom = Settings {
            asr_provider: AsrProvider::Custom,
            ..Settings::default()
        };
        assert!(matches!(
            Asr::from_settings_with_env(&missing_custom, |_| None),
            Asr::Unavailable(message) if message.contains("Custom API base URL")
        ));
    }

    #[test]
    fn custom_env_base_url_works_with_or_without_an_api_key() {
        let defaults = Settings::default();
        let env = "https://environment.internal/v1";
        assert!(matches!(
            Asr::from_settings_with_env(&defaults, |name| match name {
                "ANNOTATOR_API_BASE_URL" => Some(env.into()),
                _ => None,
            }),
            Asr::Remote { base_url, api_key, .. } if base_url.as_str() == env && api_key.is_empty()
        ));
        assert!(matches!(
            Asr::from_settings_with_env(&defaults, |name| match name {
                "ANNOTATOR_API_BASE_URL" => Some("invalid".into()),
                _ => None,
            }),
            Asr::Unavailable(_)
        ));
    }

    #[test]
    fn remote_asr_model_uses_override_when_present() {
        assert_eq!(
            remote_asr_model(&ApiBaseUrl::openai(), Some(" gpt-4o-transcribe "), false),
            "gpt-4o-transcribe"
        );
        assert_eq!(
            remote_asr_model(&ApiBaseUrl::default(), Some("google/gemini-2.5-flash"), true),
            "google/gemini-2.5-flash"
        );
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
            model_override: Some("google/gemini-2.5-flash".into()),
        };
        let second = load_engines(&store, &next, &lease).unwrap();
        assert!(!Arc::ptr_eq(&first.asr, &second.asr));
        assert_eq!(second.asr.name(), "openrouter:google/gemini-2.5-flash");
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
