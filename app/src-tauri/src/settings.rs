//! User settings stored as `settings.json` in the app's data folder.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Result;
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub retention: Retention,
    /// The first-launch retention notice was answered; no audio is deleted automatically before.
    pub retention_notice_answered: bool,
}

impl Settings {
    /// `settings.json` next to the meetings folder.
    pub fn default_path() -> PathBuf {
        Library::default_root().with_file_name("settings.json")
    }

    /// The defaults when the file is missing or unreadable, so a damaged file never enables deletion.
    pub fn load(path: &Path) -> Self {
        fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<()> {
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
    }

    #[test]
    fn saving_replaces_the_file_in_one_step_and_creates_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data").join("settings.json");
        let settings = Settings {
            retention: Retention::Never,
            retention_notice_answered: true,
        };
        settings.save(&path).unwrap();
        assert_eq!(Settings::load(&path), settings);
        Settings::default().save(&path).unwrap();
        assert_eq!(Settings::load(&path), Settings::default());
        // Written to a temporary file and renamed, so only the settings file is left.
        let names: Vec<_> = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["settings.json"]);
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
}
