#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("audio: {0}")]
    Audio(String),
    #[error("model: {0}")]
    Model(String),
    #[error("asr: {0}")]
    Asr(String),
    #[error("vad: {0}")]
    Vad(String),
    #[error("diarization: {0}")]
    Diarization(String),
    #[error("openrouter: {0}")]
    OpenRouter(String),
    /// The key or account was refused (HTTP 401/402/403), so every further request fails too.
    #[error("openrouter: {0}")]
    Refused(String),
    #[error("notes: {0}")]
    Notes(String),
    #[error("the model returned notes in an unexpected format: {0}")]
    NotesFormat(String),
    #[error("{0}")]
    Qa(String),
    #[error("The model returned an unreadable answer. Try again.")]
    QaFormat,
    #[error("cancelled")]
    Cancelled,
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

impl Error {
    /// Retrying the remaining clips cannot help after this error.
    pub fn ends_run(&self) -> bool {
        matches!(self, Error::Cancelled | Error::Refused(_))
    }
}

pub type Result<T> = std::result::Result<T, Error>;
