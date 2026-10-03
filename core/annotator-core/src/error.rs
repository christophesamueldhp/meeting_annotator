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
    #[error("notes: {0}")]
    Notes(String),
    #[error("the model returned notes in an unexpected format: {0}")]
    NotesFormat(String),
    #[error("cancelled")]
    Cancelled,
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, Error>;
