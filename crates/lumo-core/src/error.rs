//! Errors shared by every crate; the web maps them to HTTP codes, the CLI to exit codes (design §10).

pub const BUSY_MESSAGE: &str = "Фото сейчас обрабатывается — подождите";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("not found: {0}")]
    NotFound(String),
    #[error("{BUSY_MESSAGE}")]
    Busy,
    #[error("{0}")]
    BadInput(String),
    #[error("{0}")]
    History(String),
    #[error("{0}")]
    Codex(String),
    #[error("{0}")]
    Provider(String),
    #[error("{0}")]
    Image(String),
    #[error("{0}")]
    Cancelled(String),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
}

pub type Result<T> = std::result::Result<T, Error>;
