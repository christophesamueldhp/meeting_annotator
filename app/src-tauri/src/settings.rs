use std::collections::HashSet;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use annotator_core::asr::{AsrOptions, Lang};
use annotator_core::openrouter::ApiBaseUrl;
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

use crate::library::{Library, write_atomic_private};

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AsrProvider {
    #[default]
    Auto,
    Local,
    Openai,
    Openrouter,
    Custom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotesProviderChoice {
    #[default]
    Auto,
    Openai,
    Openrouter,
    Custom,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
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
    #[serde(default)]
    pub asr_provider: AsrProvider,
    #[serde(default)]
    pub asr_model: Option<String>,
    #[serde(default)]
    pub notes_provider: NotesProviderChoice,
    #[serde(default)]
    pub notes_model: Option<String>,
    #[serde(default)]
    pub custom_base_url: Option<String>,
    #[serde(default)]
    pub openai_api_key: Option<String>,
    #[serde(default)]
    pub openrouter_api_key: Option<String>,
    #[serde(default)]
    pub custom_api_key: Option<String>,
}

impl fmt::Debug for Settings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let redact = |key: &Option<String>| key.as_ref().map(|_| "[redacted]");
        f.debug_struct("Settings")
            .field("retention", &self.retention)
            .field("retention_notice_answered", &self.retention_notice_answered)
            .field("asr_lang", &self.asr_lang)
            .field("mic_device", &self.mic_device)
            .field("system_device", &self.system_device)
            .field("redact_pii_for_cloud", &self.redact_pii_for_cloud)
            .field("redaction_terms", &self.redaction_terms)
            .field("local_live_draft", &self.local_live_draft)
            .field("automatic_notes", &self.automatic_notes)
            .field("asr_provider", &self.asr_provider)
            .field("asr_model", &self.asr_model)
            .field("notes_provider", &self.notes_provider)
            .field("notes_model", &self.notes_model)
            .field("custom_base_url", &self.custom_base_url)
            .field("openai_api_key", &redact(&self.openai_api_key))
            .field("openrouter_api_key", &redact(&self.openrouter_api_key))
            .field("custom_api_key", &redact(&self.custom_api_key))
            .finish()
    }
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
            asr_provider: AsrProvider::default(),
            asr_model: None,
            notes_provider: NotesProviderChoice::default(),
            notes_model: None,
            custom_base_url: None,
            openai_api_key: None,
            openrouter_api_key: None,
            custom_api_key: None,
        }
    }
}

fn clean_opt(value: &mut Option<String>) {
    *value = value
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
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
        settings.clean_provider_fields();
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

    fn clean_provider_fields(&mut self) {
        clean_opt(&mut self.asr_model);
        clean_opt(&mut self.notes_model);
        clean_opt(&mut self.custom_base_url);
        clean_opt(&mut self.openai_api_key);
        clean_opt(&mut self.openrouter_api_key);
        clean_opt(&mut self.custom_api_key);
    }

    pub fn save_preferences(mut self, path: &Path) -> Result<Self> {
        ensure!(
            Lang::parse(&self.asr_lang).is_some(),
            "Transcription language must be id, en, or auto."
        );
        self.clean_terms();
        self.clean_provider_fields();
        if let Some(url) = &self.custom_base_url {
            let parsed = ApiBaseUrl::parse(url)?;
            self.custom_base_url = Some(parsed.as_str().to_owned());
        }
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
        write_atomic_private(path, serde_json::to_string_pretty(self)?.as_bytes())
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
            asr_provider: AsrProvider::Auto,
            asr_model: None,
            notes_provider: NotesProviderChoice::Auto,
            notes_model: None,
            custom_base_url: None,
            openai_api_key: None,
            openrouter_api_key: None,
            custom_api_key: None,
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
        assert_eq!(loaded.asr_provider, AsrProvider::Auto);
        assert_eq!(loaded.notes_provider, NotesProviderChoice::Auto);
        assert_eq!(loaded.custom_base_url, None);
        assert_eq!(loaded.openai_api_key, None);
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
    fn provider_fields_are_trimmed_validated_and_redacted_in_debug() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");

        let saved = Settings {
            asr_provider: AsrProvider::Custom,
            asr_model: Some("  whisper-large-v3  ".into()),
            notes_provider: NotesProviderChoice::Openrouter,
            notes_model: Some("   ".into()),
            custom_base_url: Some("  http://localhost:11434/v1/  ".into()),
            openai_api_key: Some("  sk-openai-secret  ".into()),
            openrouter_api_key: Some("  sk-or-secret ".into()),
            custom_api_key: Some("  ".into()),
            ..Settings::default()
        }
        .save_preferences(&path)
        .unwrap();

        assert_eq!(saved.asr_provider, AsrProvider::Custom);
        assert_eq!(saved.asr_model.as_deref(), Some("whisper-large-v3"));
        assert_eq!(saved.notes_provider, NotesProviderChoice::Openrouter);
        assert_eq!(saved.notes_model, None);
        assert_eq!(
            saved.custom_base_url.as_deref(),
            Some("http://localhost:11434/v1")
        );
        assert_eq!(saved.openai_api_key.as_deref(), Some("sk-openai-secret"));
        assert_eq!(saved.openrouter_api_key.as_deref(), Some("sk-or-secret"));
        assert_eq!(saved.custom_api_key, None);
        assert_eq!(Settings::load(&path), saved);

        let debug = format!("{saved:?}");
        assert!(!debug.contains("sk-openai-secret"));
        assert!(!debug.contains("sk-or-secret"));

        for invalid_url in [
            "http://example.com/v1",
            "https://user:pass@example.com/v1",
            "https://example.com/v1?x=1",
            "https://example.com/v1#frag",
            "not-a-url",
        ] {
            let err = Settings {
                custom_base_url: Some(invalid_url.into()),
                ..saved.clone()
            }
            .save_preferences(&path)
            .unwrap_err();
            assert!(
                !err.to_string().contains("pass"),
                "error leaked credentials for {invalid_url}: {err}"
            );
        }
        assert_eq!(Settings::load(&path), saved);
    }

    #[cfg(unix)]
    #[test]
    fn settings_file_is_saved_with_owner_only_permissions() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, "{}").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();

        Settings {
            openai_api_key: Some("sk-owner-only".into()),
            ..Settings::default()
        }
        .save_preferences(&path)
        .unwrap();

        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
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
