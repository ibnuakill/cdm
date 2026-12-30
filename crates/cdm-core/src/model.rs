use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DownloadStatus {
    Queued,
    Probing,
    Downloading,
    Paused,
    Completed,
    Failed(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Segment {
    pub index: u8,
    pub start: u64,
    pub end: u64,
    pub downloaded: u64,
}

impl Segment {
    pub fn remaining_start(&self) -> u64 {
        self.start + self.downloaded
    }

    pub fn is_complete(&self) -> bool {
        self.start + self.downloaded > self.end
    }
}

#[derive(Debug, Clone)]
pub struct ProbeResult {
    pub final_url: String,
    pub filename: String,
    pub total_bytes: Option<u64>,
    pub supports_range: bool,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    /// User-Agent yang berhasil dipakai probe; dipakai juga oleh engine.
    pub user_agent: String,
    /// Checksum yang diiklankan server (Repr-Digest/Digest/x-goog-hash/Content-MD5),
    /// dalam format `sha256:<hex>` atau `md5:<hex>`.
    pub server_checksum: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadTask {
    pub id: Uuid,
    pub url: String,
    pub filename: String,
    pub destination: PathBuf,
    pub total_bytes: Option<u64>,
    pub downloaded_bytes: u64,
    pub status: DownloadStatus,
    pub connections: u8,
    pub segments: Vec<Segment>,
    /// Deskripsi opsional yang diisi user di dialog Download File Info.
    #[serde(default)]
    pub description: Option<String>,
    /// Folder tujuan asli (sebelum nama file ditempel) untuk dialog info.
    #[serde(default)]
    pub save_dir: Option<String>,
    /// Task ini dijalankan oleh engine torrent, bukan HTTP.
    #[serde(default)]
    pub is_torrent: bool,
    /// Pilihan kualitas YouTube (itag muxed), dari panel ekstensi.
    #[serde(default)]
    pub itag: Option<u32>,
    /// Validator server untuk resume aman (If-Range / deteksi file berubah).
    #[serde(default)]
    pub etag: Option<String>,
    #[serde(default)]
    pub last_modified: Option<String>,
    /// SHA-256 (hex) yang diharapkan; diverifikasi sebelum file di-rename.
    #[serde(default)]
    pub expected_checksum: Option<String>,
    /// User-Agent dari browser (ekstensi) atau fallback yang dipakai server.
    #[serde(default)]
    pub user_agent: Option<String>,
    /// Halaman asal (Referer) yang dikirim ekstensi, untuk server anti-hotlink.
    #[serde(default)]
    pub referrer: Option<String>,
    /// URL mirror/cadangan; dicoba berurutan bila sumber utama gagal.
    #[serde(default)]
    pub mirrors: Vec<String>,
    /// Jumlah segmen HLS yang sudah selesai diunduh (untuk resume).
    #[serde(default)]
    pub hls_segments_done: usize,
}

impl DownloadTask {
    pub fn new(url: impl Into<String>, filename: impl Into<String>, destination: PathBuf) -> Self {
        Self {
            id: Uuid::new_v4(),
            url: url.into(),
            filename: filename.into(),
            destination,
            total_bytes: None,
            downloaded_bytes: 0,
            status: DownloadStatus::Queued,
            connections: 4,
            segments: Vec::new(),
            description: None,
            save_dir: None,
            is_torrent: false,
            itag: None,
            etag: None,
            last_modified: None,
            expected_checksum: None,
            user_agent: None,
            referrer: None,
            mirrors: Vec::new(),
            hls_segments_done: 0,
        }
    }

    pub fn part_path(&self) -> PathBuf {
        let mut p = self.destination.as_os_str().to_os_string();
        p.push(".cdmpart");
        PathBuf::from(p)
    }
}

#[derive(Debug, Clone)]
pub enum DownloadEvent {
    Started {
        id: Uuid,
        filename: String,
        total_bytes: Option<u64>,
    },
    Progress {
        id: Uuid,
        downloaded_bytes: u64,
        total_bytes: Option<u64>,
        speed_bps: u64,
    },
    /// Snapshot periodik untuk persistensi state (crash-safe).
    Checkpoint {
        id: Uuid,
        downloaded_bytes: u64,
        segments: Vec<Segment>,
    },
    Paused {
        id: Uuid,
        task: DownloadTask,
    },
    Completed {
        id: Uuid,
    },
    Failed {
        id: Uuid,
        error: String,
    },
}

/// Membagi ukuran file menjadi `connections` segmen byte yang merata.
pub fn build_segments(total_bytes: u64, connections: u8) -> Vec<Segment> {
    if total_bytes == 0 || connections <= 1 {
        return vec![Segment {
            index: 0,
            start: 0,
            end: total_bytes.saturating_sub(1),
            downloaded: 0,
        }];
    }

    let count = u64::from(connections).min(total_bytes);
    let chunk = total_bytes / count;
    let mut segments = Vec::with_capacity(count as usize);

    for i in 0..count {
        let start = i * chunk;
        let end = if i == count - 1 {
            total_bytes - 1
        } else {
            (i + 1) * chunk - 1
        };
        segments.push(Segment {
            index: i as u8,
            start,
            end,
            downloaded: 0,
        });
    }

    segments
}
