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

pub fn config_path() -> PathBuf {
    default_state_path()
        .parent()
        .map(|p| p.join("config.json"))
        .unwrap_or_else(|| PathBuf::from("config.json"))
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct AppConfig {
    #[serde(default)]
    pub save_dir: Option<String>,
    /// Folder tujuan per kategori (mis. "Documents" -> "D:\\Data\\Docs").
    #[serde(default)]
    pub category_dirs: std::collections::HashMap<String, String>,
    /// Jalankan CDM otomatis saat login Windows.
    #[serde(default)]
    pub autostart: Option<bool>,
    /// Jumlah unduhan paralel maksimum.
    #[serde(default)]
    pub max_concurrent: Option<usize>,
    /// Port listen torrent (0 = acak).
    #[serde(default)]
    pub torrent_port: Option<u16>,
    /// Batas kecepatan global dalam byte/detik (None = tanpa batas).
    #[serde(default)]
    pub speed_limit_bps: Option<u64>,
    /// Tampilkan dialog konfirmasi saat menghapus entri.
    #[serde(default)]
    pub confirm_delete: Option<bool>,
    /// Deteksi otomatis URL di clipboard (buka dialog download).
    #[serde(default)]
    pub clipboard_watch: Option<bool>,
    /// Sort kolom tabel yang terakhir dipakai: (indeks kolom, naik?).
    #[serde(default)]
    pub sort: Option<(usize, bool)>,
    /// Aturan khusus per-host (User-Agent, Referer, jumlah koneksi).
    #[serde(default)]
    pub site_rules: std::collections::HashMap<String, SiteRule>,
    /// Mode proxy: "system" (default), "direct", atau "manual".
    #[serde(default)]
    pub proxy_mode: Option<String>,
    /// URL proxy untuk mode manual (mis. "http://127.0.0.1:8080").
    #[serde(default)]
    pub proxy_url: Option<String>,
    /// Daftar bypass untuk mode manual (dipisah koma/titik-koma).
    #[serde(default)]
    pub proxy_bypass: Option<String>,
    /// ID ekstensi tambahan (mis. ID dari Edge Add-ons) yang boleh memakai
    /// native messaging host selain ID utama dari `key` manifest.
    #[serde(default)]
    pub extension_ids: Vec<String>,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct SiteRule {
    #[serde(default)]
    pub user_agent: Option<String>,
    #[serde(default)]
    pub referrer: Option<String>,
    #[serde(default)]
    pub connections: Option<u8>,
}

pub fn load_config_sync() -> AppConfig {
    let path = config_path();
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return AppConfig::default();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

pub fn save_config_sync(cfg: &AppConfig) {
    let path = config_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(cfg) {
        let _ = std::fs::write(&path, json);
    }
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
