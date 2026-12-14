use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use annotator_core::asr::{AsrOptions, Lang};
use annotator_core::openrouter::ApiBaseUrl;
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

use crate::library::{Library, write_atomic};

/// How long a meeting's audio is kept, counted from the meeting's creation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Retention {
    Days7,
    #[default]
    Days30,
    Days90,
    Never,
}

impl Retention {
    pub fn days(self) -> Option<u64> {
        match self {
            Self::Days7 => Some(7),
            Self::Days30 => Some(30),
            Self::Days90 => Some(90),
            Self::Never => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub retention: Retention,
    /// The first-launch retention notice was answered; no audio is deleted automatically before.
    pub retention_notice_answered: bool,
    pub asr_lang: String,
    pub glossary: Vec<String>,
    pub mic_device: Option<String>,
    pub system_device: Option<String>,
    pub api_base_url: Option<String>,
    pub notes_api_base_url: Option<String>,
    pub notes_model: Option<String>,
    #[serde(default)]
    pub redact_pii_for_cloud: bool,
    #[serde(default)]
    pub redaction_terms: Vec<String>,
    #[serde(default)]
    pub local_live_draft: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            retention: Retention::default(),
            retention_notice_answered: false,
            asr_lang: AsrOptions::default().lang.code().into(),
            glossary: Vec::new(),
            mic_device: None,
            system_device: None,
            api_base_url: None,
            notes_api_base_url: None,
            notes_model: None,
            redact_pii_for_cloud: false,
            redaction_terms: Vec::new(),
            local_live_draft: false,
        }
    }
}

impl Settings {
    pub fn default_path() -> PathBuf {
        Library::default_root().with_file_name("settings.json")
    }

    pub fn load(path: &Path) -> Self {
        let mut settings: Self = fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        if Lang::parse(&settings.asr_lang).is_none() {
            settings.asr_lang = Self::default().asr_lang;
        }
        settings.clean_terms();
        settings
    }

    pub fn asr_options(&self) -> AsrOptions {
        AsrOptions {
            lang: Lang::parse(&self.asr_lang).unwrap_or(AsrOptions::default().lang),
            glossary: self.glossary.clone(),
        }
    }

    fn clean_terms(&mut self) {
        fn lines(terms: &[String]) -> impl Iterator<Item = &str> {
            terms
                .iter()
                .flat_map(|term| term.lines())
                .map(str::trim)
                .filter(|term| !term.is_empty())
        }
        self.glossary = lines(&self.glossary).map(str::to_owned).collect();
        let mut seen = HashSet::new();
        self.redaction_terms = lines(&self.redaction_terms)
            .filter(|term| seen.insert(term.to_lowercase()))
            .map(str::to_owned)
            .collect();
    }

    pub fn save_preferences(mut self, path: &Path) -> Result<Self> {
        ensure!(
            Lang::parse(&self.asr_lang).is_some(),
            "Transcription language must be id, en, or auto."
        );
        self.clean_terms();
        self.api_base_url = normalize_api_base_url(self.api_base_url.as_deref())?;
        self.notes_api_base_url = normalize_api_base_url(self.notes_api_base_url.as_deref())?;
        self.notes_model = nonblank(self.notes_model.as_deref()).map(str::to_owned);
        Self::update(path, |current| {
            self.retention_notice_answered = current.retention_notice_answered;
            *current = self;
        })
    }

    pub fn update(path: &Path, edit: impl FnOnce(&mut Self)) -> Result<Self> {
        static WRITES: Mutex<()> = Mutex::new(());
        let _guard = crate::lock(&WRITES);
        let mut settings = Self::load(path);
        edit(&mut settings);
        settings.save(path)?;
        Ok(settings)
    }

    fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        write_atomic(path, serde_json::to_string_pretty(self)?.as_bytes())
    }
}

pub(crate) fn nonblank(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

fn normalize_api_base_url(value: Option<&str>) -> Result<Option<String>> {
    Ok(nonblank(value)
        .map(ApiBaseUrl::parse)
        .transpose()?
        .map(|url| url.as_str().to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_or_unreadable_file_gives_the_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let defaults = Settings {
            retention: Retention::Days30,
            retention_notice_answered: false,
            asr_lang: "id".into(),
            glossary: vec![],
            mic_device: None,
            system_device: None,
            api_base_url: None,
            notes_api_base_url: None,
            notes_model: None,
            redact_pii_for_cloud: false,
            redaction_terms: Vec::new(),
            local_live_draft: false,
        };
        assert_eq!(Settings::load(&path), defaults);
        for broken in [
            "not json",
            r#"{"retention":"days5","retention_notice_answered":true}"#,
        ] {
            std::fs::write(&path, broken).unwrap();
            assert_eq!(Settings::load(&path), defaults, "{broken}");
        }
    }

    #[test]
    fn a_file_without_the_notice_flag_counts_as_not_answered() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, r#"{"retention":"days7"}"#).unwrap();
        let loaded = Settings::load(&path);
        assert_eq!(loaded.retention, Retention::Days7);
        assert!(!loaded.retention_notice_answered);
        assert_eq!(loaded.asr_lang, "id");
        assert!(loaded.glossary.is_empty());
        assert_eq!(loaded.mic_device, None);
        assert_eq!(loaded.system_device, None);
        assert_eq!(loaded.api_base_url, None);
        assert_eq!(loaded.notes_api_base_url, None);
        assert_eq!(loaded.notes_model, None);
        assert!(!loaded.redact_pii_for_cloud);
        assert!(loaded.redaction_terms.is_empty());
        assert!(!loaded.local_live_draft);
    }

    #[test]
    fn notes_preferences_are_independent_normalized_and_persisted() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let saved = Settings {
            notes_api_base_url: Some("  http://localhost:11434/v1/ ".into()),
            notes_model: Some(" gemma3:27b ".into()),
            ..Settings::default()
        }
        .save_preferences(&path)
        .unwrap();
        assert_eq!(saved.api_base_url, None);
        assert_eq!(
            saved.notes_api_base_url.as_deref(),
            Some("http://localhost:11434/v1")
        );
        assert_eq!(saved.notes_model.as_deref(), Some("gemma3:27b"));
        assert_eq!(Settings::load(&path), saved);
        for url in [
            "file:///tmp/models",
            "http://user:secret@localhost/v1",
            "http://localhost/v1?x=1",
        ] {
            let invalid = Settings {
                notes_api_base_url: Some(url.into()),
                ..saved.clone()
            };
            assert!(invalid.save_preferences(&path).is_err());
            assert_eq!(Settings::load(&path), saved);
        }
        let cleared = Settings {
            notes_api_base_url: Some(" \t ".into()),
            notes_model: Some(" \n ".into()),
            ..saved
        }
        .save_preferences(&path)
        .unwrap();
        assert_eq!(cleared, Settings::default());
        assert_eq!(Settings::load(&path), cleared);
    }

    #[test]
    fn saving_replaces_the_file_in_one_step_and_creates_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data").join("settings.json");
        let settings = Settings {
            retention: Retention::Never,
            retention_notice_answered: true,
            ..Settings::default()
        };
        settings.save(&path).unwrap();
        assert_eq!(Settings::load(&path), settings);
        Settings::default().save(&path).unwrap();
        assert_eq!(Settings::load(&path), Settings::default());
        let names: Vec<_> = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["settings.json"]);
    }

    #[test]
    fn preferences_validate_language_clean_glossary_and_preserve_the_notice() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        Settings::update(&path, |s| s.retention_notice_answered = true).unwrap();
        for (code, lang) in [("id", Lang::Id), ("en", Lang::En), ("auto", Lang::Auto)] {
            let preferences = Settings {
                retention: Retention::Days90,
                asr_lang: code.into(),
                glossary: vec!["  Budi  ".into(), "  \nCeiba\r\nHelix ".into()],
                redact_pii_for_cloud: true,
                redaction_terms: vec!["  Pilot A \r\n \nClient ".into(), "pilot a".into()],
                mic_device: Some("Microphone".into()),
                system_device: Some("Speakers".into()),
                ..Settings::default()
            };
            let saved = preferences.save_preferences(&path).unwrap();
            assert!(saved.retention_notice_answered);
            assert_eq!(saved.asr_options().lang, lang);
            assert_eq!(saved.asr_options().glossary, ["Budi", "Ceiba", "Helix"]);
            assert!(saved.redact_pii_for_cloud);
            assert_eq!(saved.redaction_terms, ["Pilot A", "Client"]);
            assert_eq!(Settings::load(&path), saved);
        }
        let previous = Settings::load(&path);
        assert!(
            Settings {
                asr_lang: "fr".into(),
                ..previous.clone()
            }
            .save_preferences(&path)
            .is_err()
        );
        assert_eq!(Settings::load(&path), previous);
        let updated = Settings::update(&path, |s| s.retention = Retention::Never).unwrap();
        assert_eq!(
            updated,
            Settings {
                retention: Retention::Never,
                ..previous
            }
        );
    }

    #[test]
    fn periods_are_7_30_90_days_or_never() {
        let days = [
            Retention::Days7,
            Retention::Days30,
            Retention::Days90,
            Retention::Never,
        ]
        .map(Retention::days);
        assert_eq!(days, [Some(7), Some(30), Some(90), None]);
    }

    #[test]
    fn persists_the_custom_base_url_and_local_live_draft_preference() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let saved = Settings {
            api_base_url: Some("  http://models.internal:8000/v1/  ".into()),
            local_live_draft: true,
            ..Settings::default()
        }
        .save_preferences(&path)
        .unwrap();
        assert_eq!(
            saved.api_base_url.as_deref(),
            Some("http://models.internal:8000/v1")
        );
        assert!(saved.local_live_draft);
        assert_eq!(Settings::load(&path), saved);

        for rejected in ["file:///tmp/models", "https://key@host/v1", "missing host"] {
            let invalid = Settings {
                api_base_url: Some(rejected.into()),
                ..saved.clone()
            };
            assert!(invalid.save_preferences(&path).is_err());
            assert_eq!(Settings::load(&path), saved);
        }

        let cleared = Settings {
            api_base_url: Some("   ".into()),
            local_live_draft: false,
            ..saved
        }
        .save_preferences(&path)
        .unwrap();
        assert_eq!(cleared.api_base_url, None);
        assert!(!cleared.local_live_draft);
        assert_eq!(Settings::load(&path), cleared);
    }
}
