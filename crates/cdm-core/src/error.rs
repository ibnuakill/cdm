use thiserror::Error;

#[derive(Debug, Error)]
pub enum DownloadError {
    #[error("HTTP error: {0}")]
    Http(#[from] reqwest::Error),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Server returned unexpected status: {0}")]
    UnexpectedStatus(reqwest::StatusCode),

    #[error("Task not found: {0}")]
    TaskNotFound(uuid::Uuid),

    #[error("Download paused")]
    Paused,
}
