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

    #[error("YouTube: {0}")]
    Youtube(String),

    #[error("File di server berubah saat diunduh: {0}")]
    FileChanged(String),

    #[error("Unduhan terpotong: {0}")]
    ShortBody(String),

    #[error("Respons Range tidak valid: {0}")]
    BadRange(String),

    #[error("Server mengabaikan Range: {0}")]
    RangeIgnored(String),

    #[error("Checksum tidak cocok: {0}")]
    ChecksumMismatch(String),

    #[error("Server minta tunggu: {0} detik")]
    RetryAfter(u64),

    #[error("Tidak didukung: {0}")]
    Unsupported(String),
}
