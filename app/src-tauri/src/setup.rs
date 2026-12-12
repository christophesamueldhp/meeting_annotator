use std::cell::Cell;
use std::time::{Duration, Instant};

use annotator_core::asr::AsrEngine;
use annotator_core::asr::openrouter::{FINAL_MODEL, OpenRouterEngine};
use annotator_core::asr::whisper::WhisperEngine;
use annotator_core::config;
use annotator_core::diarize::SherpaDiarizer;
use annotator_core::models::{ModelFile, ModelStore};
use annotator_core::openrouter::{API_BASE_URL_ENV, ApiBaseUrl};
use annotator_core::vad::SileroVad;
use anyhow::{Result, bail};
use serde::Serialize;

use crate::jobs::LoadedEngines;
use crate::secrets::{ApiKeySource, SecretStore};
use crate::settings::Settings;

const PROGRESS_INTERVAL: Duration = Duration::from_millis(200);

#[derive(Clone, PartialEq, Eq)]
pub enum Asr {
    Remote {
        base_url: ApiBaseUrl,
        api_key: String,
        key_source: ApiKeySource,
    },
    Local,
    Unavailable(String),
}

impl Asr {
    pub(crate) fn from_env(settings: &Settings, secrets: &dyn SecretStore) -> Self {
        Self::from_config(
            settings.api_base_url.as_deref(),
            std::env::var(API_BASE_URL_ENV).ok().as_deref(),
            secrets,
            |name| std::env::var(name).ok(),
        )
    }

    fn from_config(
        saved_url: Option<&str>,
        env_url: Option<&str>,
        secrets: &dyn SecretStore,
        read_env: impl FnOnce(&str) -> Option<String>,
    ) -> Self {
        let base_url = match endpoint(saved_url, env_url) {
            Ok(url) => url,
            Err(e) => return Self::Unavailable(e.to_string()),
        };
        let stored = match secrets.get((&base_url).into()) {
            Ok(key) => key,
            Err(_) => {
                crate::log::warn("could not read the API key from the system credential store");
                None
            }
        };
        Self::for_endpoint(base_url, stored, read_env)
    }

    pub(crate) fn update_key(
        settings: &Settings,
        secrets: &dyn SecretStore,
        key: Option<&str>,
    ) -> Result<Self> {
        let base_url = endpoint(
            settings.api_base_url.as_deref(),
            std::env::var(API_BASE_URL_ENV).ok().as_deref(),
        )?;
        Self::change_key(base_url, secrets, key, |name| std::env::var(name).ok())
    }

    fn change_key(
        base_url: ApiBaseUrl,
        secrets: &dyn SecretStore,
        key: Option<&str>,
        read_env: impl FnOnce(&str) -> Option<String>,
    ) -> Result<Self> {
        let account = (&base_url).into();
        let stored = if let Some(key) = key {
            let key = key.trim();
            anyhow::ensure!(!key.is_empty(), "Enter an API key to save.");
            secrets.set(account, key)?;
            Some(key.to_owned())
        } else {
            secrets.delete(account)?;
            None
        };
        Ok(Self::for_endpoint(base_url, stored, read_env))
    }

    fn for_endpoint(
        base_url: ApiBaseUrl,
        stored: Option<String>,
        read_env: impl FnOnce(&str) -> Option<String>,
    ) -> Self {
        let nonempty = |key: String| {
            let key = key.trim();
            (!key.is_empty()).then(|| key.to_owned())
        };
        let (api_key, key_source) = if let Some(key) = stored.and_then(nonempty) {
            (key, ApiKeySource::Keychain)
        } else if let Some(key) = read_env(base_url.key_env()).and_then(nonempty) {
            (key, ApiKeySource::Env)
        } else {
            (String::new(), ApiKeySource::None)
        };
        if base_url.is_openrouter() && key_source == ApiKeySource::None {
            Self::Local
        } else {
            Self::Remote {
                base_url,
                api_key,
                key_source,
            }
        }
    }
}

fn endpoint(saved_url: Option<&str>, env_url: Option<&str>) -> Result<ApiBaseUrl> {
    let configured = [saved_url, env_url]
        .into_iter()
        .flatten()
        .find(|url| !url.trim().is_empty());
    Ok(configured
        .map(ApiBaseUrl::parse)
        .transpose()?
        .unwrap_or_default())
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

pub fn load_engines(store: &ModelStore, asr: &Asr) -> Result<LoadedEngines> {
    if !missing(store, asr).is_empty() {
        bail!("Speech models are missing. Download them in Settings.");
    }
    let threads = config::default_threads();
    let (engine, concurrency): (Box<dyn AsrEngine>, usize) = match asr {
        Asr::Remote {
            base_url, api_key, ..
        } => (
            Box::new(OpenRouterEngine::for_endpoint(
                FINAL_MODEL,
                base_url,
                api_key,
            )?),
            config::OPENROUTER_CONCURRENCY,
        ),
        Asr::Local => {
            let key = config::default_final_model();
            (
                Box::new(WhisperEngine::load(&store.path(key)?, key, threads)?),
                1,
            )
        }
        Asr::Unavailable(error) => bail!("{error}"),
    };
    Ok(LoadedEngines {
        asr: engine,
        concurrency,
        diarizer: Box::new(SherpaDiarizer::from_store(store)?),
        vad: Box::new(SileroVad::new(&store.path(config::VAD_MODEL)?)?),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::tests::MemoryStore;

    fn openrouter() -> Asr {
        Asr::Remote {
            base_url: ApiBaseUrl::default(),
            api_key: "test-key".into(),
            key_source: ApiKeySource::Env,
        }
    }

    #[test]
    fn asr_uses_openrouter_only_with_a_non_empty_key() {
        for key in [None, Some(""), Some("  ")] {
            assert!(matches!(
                Asr::from_config(None, None, &MemoryStore::default(), |_| key
                    .map(str::to_owned)),
                Asr::Local
            ));
        }
        assert!(matches!(
            Asr::from_config(None, None, &MemoryStore::default(), |name| {
                assert_eq!(name, "OPENROUTER_API_KEY");
                Some(" k ".into())
            }),
            Asr::Remote { base_url, api_key, .. } if base_url.is_openrouter() && api_key == "k"
        ));
    }

    #[test]
    fn a_saved_custom_endpoint_takes_precedence_and_can_run_without_an_api_key() {
        let saved = "http://settings.internal/v1";
        let env = "https://environment.internal/v1";
        for (setting, expected) in [(Some(saved), saved), (None, env), (Some(" "), env)] {
            let asr = Asr::from_config(setting, Some(env), &MemoryStore::default(), |name| {
                assert_eq!(name, "ANNOTATOR_API_KEY");
                None
            });
            assert!(matches!(asr, Asr::Remote { base_url, api_key, .. }
                if base_url.as_str() == expected && api_key.is_empty()));
        }
        assert!(matches!(
            Asr::from_config(
                Some("invalid"),
                Some(env),
                &MemoryStore::default(),
                |_| unreachable!()
            ),
            Asr::Unavailable(_)
        ));
    }

    #[test]
    fn stored_credentials_take_precedence_and_are_isolated_by_provider() {
        let secrets = MemoryStore::default();
        let default = ApiBaseUrl::default();
        let custom = ApiBaseUrl::parse("http://models.internal/v1").unwrap();
        for (url, key) in [(&default, "router-key"), (&custom, "custom-key")] {
            let changed = Asr::change_key(url.clone(), &secrets, Some(&format!(" {key} ")), |_| {
                panic!("the environment is only a fallback")
            })
            .unwrap();
            assert!(matches!(changed, Asr::Remote {
                base_url, api_key, key_source: ApiKeySource::Keychain
            } if &base_url == url && api_key == key));
        }
        for (url, key) in [(&default, "router-key"), (&custom, "custom-key")] {
            assert!(matches!(
                Asr::from_config(Some(url.as_str()), None, &secrets, |_| unreachable!()),
                Asr::Remote { api_key, key_source: ApiKeySource::Keychain, .. } if api_key == key
            ));
        }
        assert!(matches!(
            Asr::change_key(default.clone(), &secrets, None, |var| {
                assert_eq!(var, "OPENROUTER_API_KEY");
                Some(" fallback ".into())
            }).unwrap(),
            Asr::Remote { api_key, key_source: ApiKeySource::Env, .. } if api_key == "fallback"
        ));
        assert!(matches!(
            Asr::change_key(default, &secrets, None, |_| None).unwrap(),
            Asr::Local
        ));
        assert!(Asr::change_key(custom.clone(), &secrets, Some(" "), |_| None).is_err());
        assert!(matches!(
            Asr::from_config(Some(custom.as_str()), None, &secrets, |_| unreachable!()),
            Asr::Remote { api_key, key_source: ApiKeySource::Keychain, .. } if api_key == "custom-key"
        ));
        assert!(matches!(
            Asr::change_key(custom, &secrets, None, |_| None).unwrap(),
            Asr::Remote { api_key, key_source: ApiKeySource::None, .. } if api_key.is_empty()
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
                "Speech models are missing. Download them in Settings."
            );
        }
    }
}
