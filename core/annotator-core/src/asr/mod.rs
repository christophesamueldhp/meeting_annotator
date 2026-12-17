pub mod openrouter;
pub mod whisper;

use crate::Result;
use crate::pipeline::CancelToken;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    Id,
    En,
    Auto,
}

impl Lang {
    pub fn code(self) -> &'static str {
        match self {
            Lang::Id => "id",
            Lang::En => "en",
            Lang::Auto => "auto",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "id" => Some(Lang::Id),
            "en" => Some(Lang::En),
            "auto" => Some(Lang::Auto),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct AsrOptions {
    pub lang: Lang,
    pub greedy: bool,
    /// Names and terms that may occur (Whisper prompt / chat instruction). Whisper keeps only
    /// the last ~223 prompt tokens, so a very long glossary loses its first terms.
    pub glossary: Vec<String>,
}

impl Default for AsrOptions {
    fn default() -> Self {
        Self {
            lang: Lang::Id,
            greedy: false,
            glossary: Vec::new(),
        }
    }
}

pub trait AsrEngine: Send + Sync {
    /// Transcribe one clip of 16 kHz mono audio (at most about 30 s). Engines that wait on the
    /// network return `Error::Cancelled` soon after `cancel` fires.
    fn transcribe(&self, clip: &[f32], opts: &AsrOptions, cancel: &CancelToken) -> Result<String>;
    fn name(&self) -> String;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lang_codes_roundtrip() {
        for lang in [Lang::Id, Lang::En, Lang::Auto] {
            assert_eq!(Lang::parse(lang.code()), Some(lang));
        }
        assert_eq!(Lang::parse("ms"), None);
    }
}
