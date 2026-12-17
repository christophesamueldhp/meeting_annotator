use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use annotator_core::asr::{AsrOptions, Lang};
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
    pub mic_device: Option<String>,
    pub system_device: Option<String>,
    #[serde(default)]
    pub redact_pii_for_cloud: bool,
    #[serde(default)]
    pub redaction_terms: Vec<String>,
    #[serde(default)]
    pub local_live_draft: bool,
    pub automatic_notes: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            retention: Retention::default(),
            retention_notice_answered: false,
            asr_lang: AsrOptions::default().lang.code().into(),
            mic_device: None,
            system_device: None,
            redact_pii_for_cloud: false,
            redaction_terms: Vec::new(),
            local_live_draft: false,
            automatic_notes: true,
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
            greedy: false,
            lang: Lang::parse(&self.asr_lang).unwrap_or(AsrOptions::default().lang),
            glossary: Vec::new(),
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
            mic_device: None,
            system_device: None,
            redact_pii_for_cloud: false,
            redaction_terms: Vec::new(),
            local_live_draft: false,
            automatic_notes: true,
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
        std::fs::write(
            &path,
            r#"{"retention":"days7","glossary":["Budi"],"api_base_url":"http://legacy/v1"}"#,
        )
        .unwrap();
        let loaded = Settings::load(&path);
        assert_eq!(loaded.retention, Retention::Days7);
        assert!(!loaded.retention_notice_answered);
        assert_eq!(loaded.asr_lang, "id");
        assert_eq!(loaded.mic_device, None);
        assert_eq!(loaded.system_device, None);
        assert!(loaded.automatic_notes);
        assert!(!loaded.redact_pii_for_cloud);
        assert!(loaded.redaction_terms.is_empty());
        assert!(!loaded.local_live_draft);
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
    fn preferences_validate_language_clean_redaction_terms_and_preserve_the_notice() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        Settings::update(&path, |s| s.retention_notice_answered = true).unwrap();
        for (code, lang) in [("id", Lang::Id), ("en", Lang::En), ("auto", Lang::Auto)] {
            let preferences = Settings {
                retention: Retention::Days90,
                asr_lang: code.into(),
                automatic_notes: false,
                redact_pii_for_cloud: true,
                redaction_terms: vec!["  Pilot A \r\n \nClient ".into(), "pilot a".into()],
                mic_device: Some("Microphone".into()),
                system_device: Some("Speakers".into()),
                ..Settings::default()
            };
            let saved = preferences.save_preferences(&path).unwrap();
            assert!(saved.retention_notice_answered);
            assert_eq!(saved.asr_options().lang, lang);
            assert!(saved.asr_options().glossary.is_empty());
            assert!(!saved.automatic_notes);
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
    fn persists_the_local_live_draft_preference() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let saved = Settings {
            local_live_draft: true,
            ..Settings::default()
        }
        .save_preferences(&path)
        .unwrap();
        assert!(saved.local_live_draft);
        assert_eq!(Settings::load(&path), saved);

        let cleared = Settings {
            local_live_draft: false,
            ..saved
        }
        .save_preferences(&path)
        .unwrap();
        assert!(!cleared.local_live_draft);
        assert_eq!(Settings::load(&path), cleared);
    }
}
