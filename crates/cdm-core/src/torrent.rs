//! Integrasi torrent (magnet / .torrent / URL torrent) memakai librqbit.

use crate::error::DownloadError;
use crate::model::{DownloadStatus, DownloadTask};
use librqbit::api::TorrentIdOrHash;
use librqbit::{AddTorrent, AddTorrentOptions, Session, SessionOptions};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::{broadcast, Mutex};
use uuid::Uuid;

/// Statistik live satu torrent.
#[derive(Debug, Clone, Default)]
pub struct TorrentStats {
    pub progress_bytes: u64,
    pub total_bytes: u64,
    pub downloaded_bytes: u64,
    pub uploaded_bytes: u64,
    pub down_speed_bps: u64,
    pub up_speed_bps: u64,
    pub eta_secs: Option<u64>,
    pub peers_live: u32,
    pub peers_seen: u32,
    pub finished: bool,
    pub paused: bool,
    pub error: Option<String>,
}

/// Event torrent untuk UI.
#[derive(Debug, Clone)]
pub enum TorrentEvent {
    Added { id: Uuid, name: String, total_bytes: u64 },
    Progress { id: Uuid, stats: TorrentStats },
    Completed { id: Uuid },
    Paused { id: Uuid },
    Failed { id: Uuid, error: String },
}

struct TorrentEntry {
    handle: Arc<librqbit::ManagedTorrent>,
    id: Uuid,
}

pub struct TorrentManager {
    session: Arc<Session>,
    entries: Mutex<HashMap<Uuid, TorrentEntry>>,
    event_tx: broadcast::Sender<TorrentEvent>,
}

impl TorrentManager {
    /// Membuat session torrent. `download_dir` dipakai sebagai folder default.
    pub async fn new(download_dir: PathBuf) -> Result<Arc<Self>, DownloadError> {
        let persistence = SessionOptions {
            persistence: Some(librqbit::SessionPersistenceConfig::Json {
                folder: Some(crate::store::default_state_path()
                    .parent()
                    .map(|p| p.join("torrents"))
                    .unwrap_or_else(|| PathBuf::from("torrents"))),
            }),
            ..Default::default()
        };
        let session = Session::new_with_opts(download_dir, persistence)
            .await
            .map_err(|e| DownloadError::Io(std::io::Error::other(format!("torrent session: {e}"))))?;
        let (event_tx, _) = broadcast::channel(256);
        Ok(Arc::new(Self {
            session,
            entries: Mutex::new(HashMap::new()),
            event_tx,
        }))
    }

    pub fn subscribe(&self) -> broadcast::Receiver<TorrentEvent> {
        self.event_tx.subscribe()
    }

    /// Tambah magnet / URL .torrent / bytes .torrent ke session.
    pub async fn add(
        self: &Arc<Self>,
        task_id: Uuid,
        source: TorrentSource,
        save_dir: Option<String>,
    ) -> Result<(String, u64), DownloadError> {
        let opts = AddTorrentOptions {
            output_folder: save_dir.clone(),
            overwrite: true,
            ..Default::default()
        };
        let add = match source {
            TorrentSource::Magnet(url) => AddTorrent::Url(url.into()),
            TorrentSource::TorrentBytes(bytes) => AddTorrent::TorrentFileBytes(bytes.into()),
        };
        let resp = self
            .session
            .add_torrent(add, Some(opts))
            .await
            .map_err(|e| DownloadError::Io(std::io::Error::other(format!("add torrent: {e}"))))?;
        let handle = resp
            .into_handle()
            .ok_or_else(|| DownloadError::Io(std::io::Error::other("torrent tidak menghasilkan handle")))?;
        let name = handle.name().unwrap_or_else(|| "torrent".to_string());
        let stats = handle.stats();
        self.entries.lock().await.insert(
            task_id,
            TorrentEntry {
                handle: handle.clone(),
                id: task_id,
            },
        );
        let _ = self.event_tx.send(TorrentEvent::Added {
            id: task_id,
            name: name.clone(),
            total_bytes: stats.total_bytes,
        });
        Ok((name, stats.total_bytes))
    }

    /// Jalankan loop polling statistik semua torrent aktif.
    pub fn spawn_stats_poller(self: &Arc<Self>) {
        let me = Arc::clone(self);
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_millis(500));
            loop {
                interval.tick().await;
                let snapshot: Vec<(Uuid, TorrentStats)> = {
                    let entries = me.entries.lock().await;
                    entries
                        .iter()
                        .map(|(id, e)| {
                            let st = e.handle.stats();
                            let mut out = TorrentStats {
                                progress_bytes: st.progress_bytes,
                                total_bytes: st.total_bytes,
                                downloaded_bytes: st.progress_bytes,
                                uploaded_bytes: st.uploaded_bytes,
                                finished: st.finished,
                                paused: e.handle.is_paused(),
                                error: st.error.clone(),
                                ..Default::default()
                            };
                            if let Some(live) = &st.live {
                                out.down_speed_bps = live.download_speed.as_bytes();
                                out.up_speed_bps = live.upload_speed.as_bytes();
                                // DurationWithHumanReadable tidak mengekspos Duration; pakai Display-nya.
                                out.eta_secs = live.time_remaining.as_ref().map(|d| {
                                    let text = d.to_string();
                                    parse_hms_secs(&text)
                                });
                                out.peers_live = live.snapshot.peer_stats.live;
                                out.peers_seen = live.snapshot.peer_stats.seen;
                            }
                            (*id, out)
                        })
                        .collect()
                };
                for (id, stats) in snapshot {
                    if let Some(err) = &stats.error {
                        let _ = me.event_tx.send(TorrentEvent::Failed {
                            id,
                            error: err.clone(),
                        });
                        continue;
                    }
                    if stats.finished {
                        let _ = me.event_tx.send(TorrentEvent::Completed { id });
                    }
                    let _ = me.event_tx.send(TorrentEvent::Progress { id, stats });
                }
            }
        });
    }

    pub async fn pause(&self, id: Uuid) -> Result<(), DownloadError> {
        let entries = self.entries.lock().await;
        let entry = entries.get(&id).ok_or(DownloadError::TaskNotFound(id))?;
        self.session
            .pause(&entry.handle)
            .await
            .map_err(|e| DownloadError::Io(std::io::Error::other(format!("pause torrent: {e}"))))?;
        let _ = self.event_tx.send(TorrentEvent::Paused { id });
        Ok(())
    }

    pub async fn resume(self: &Arc<Self>, id: Uuid) -> Result<(), DownloadError> {
        let entries = self.entries.lock().await;
        let entry = entries.get(&id).ok_or(DownloadError::TaskNotFound(id))?;
        self.session
            .unpause(&entry.handle)
            .await
            .map_err(|e| DownloadError::Io(std::io::Error::other(format!("resume torrent: {e}"))))?;
        Ok(())
    }

    pub async fn remove(&self, id: Uuid, delete_files: bool) -> Result<(), DownloadError> {
        let entry = self.entries.lock().await.remove(&id);
        let Some(entry) = entry else {
            return Ok(());
        };
        let hash = entry.handle.info_hash();
        self.session
            .delete(TorrentIdOrHash::Hash(hash), delete_files)
            .await
            .map_err(|e| DownloadError::Io(std::io::Error::other(format!("delete torrent: {e}"))))?;
        Ok(())
    }

    /// Daftar file di dalam torrent (kosong kalau metadata belum tersedia).
    pub async fn files(&self, id: Uuid) -> Vec<(String, u64)> {
        let entries = self.entries.lock().await;
        let Some(entry) = entries.get(&id) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let _ = entry.handle.with_metadata(|m| {
            for f in &m.file_infos {
                out.push((f.relative_filename.to_string_lossy().to_string(), f.len));
            }
        });
        out
    }

    /// Path folder output torrent.
    pub async fn output_folder(&self, id: Uuid) -> Option<PathBuf> {
        let entries = self.entries.lock().await;
        entries.get(&id).map(|e| e.handle.output_folder().to_path_buf())
    }

    pub fn is_torrent(task: &DownloadTask) -> bool {
        is_torrent_source(&task.url)
    }
}

/// Parse "HH:MM:SS" / "MM:SS" dari Display librqbit jadi detik.
fn parse_hms_secs(s: &str) -> u64 {
    let mut total = 0u64;
    for part in s.trim().split(':') {
        let Ok(n) = part.trim().parse::<u64>() else {
            return 0;
        };
        total = total * 60 + n;
    }
    total
}

/// Sumber torrent yang bisa ditambahkan.
pub enum TorrentSource {
    Magnet(String),
    TorrentBytes(Vec<u8>),
}

/// Apakah URL/string ini magnet atau URL .torrent.
pub fn is_torrent_source(s: &str) -> bool {
    let lower = s.trim().to_ascii_lowercase();
    lower.starts_with("magnet:")
        || lower.ends_with(".torrent")
        || lower.contains(".torrent?")
}

/// Status awal task torrent.
pub fn torrent_status_default(task: &mut DownloadTask) {
    task.status = DownloadStatus::Queued;
}
