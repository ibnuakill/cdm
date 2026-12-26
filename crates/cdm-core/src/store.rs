use crate::error::DownloadError;
use crate::model::{DownloadStatus, DownloadTask};
use std::path::{Path, PathBuf};
use tokio::fs;

pub fn default_state_path() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .or_else(|| std::env::var_os("XDG_DATA_HOME"))
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));

    base.join("cdm").join("tasks.json")
}

pub async fn load_tasks(path: &Path) -> Result<Vec<DownloadTask>, DownloadError> {
    if !path.exists() {
        return Ok(Vec::new());
    }

    let raw = fs::read_to_string(path).await?;
    let mut tasks: Vec<DownloadTask> = serde_json::from_str(&raw)
        .map_err(|e| DownloadError::Io(std::io::Error::new(std::io::ErrorKind::InvalidData, e)))?;

    // Task yang sedang berjalan saat aplikasi tertutup ditandai Paused agar bisa di-resume.
    for task in &mut tasks {
        if matches!(
            task.status,
            DownloadStatus::Downloading | DownloadStatus::Probing
        ) {
            task.status = DownloadStatus::Paused;
        }
    }

    Ok(tasks)
}

pub async fn save_tasks(path: &Path, tasks: &[DownloadTask]) -> Result<(), DownloadError> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).await?;
        }
    }

    let json = serde_json::to_string_pretty(tasks)
        .map_err(|e| DownloadError::Io(std::io::Error::new(std::io::ErrorKind::InvalidData, e)))?;
    fs::write(path, json).await?;
    Ok(())
}
