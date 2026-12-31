use crate::error::DownloadError;
use crate::model::{build_segments, DownloadEvent, DownloadStatus, DownloadTask, Segment};
use crate::probe::probe_url;
use reqwest::header::{CONTENT_RANGE, IF_RANGE, RANGE};
use reqwest::{Client, StatusCode};
use std::collections::HashMap;
use std::io::SeekFrom;
use std::path::Path;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::fs::{self, OpenOptions};
use tokio::io::{AsyncSeekExt, AsyncWriteExt};
use tokio::sync::{broadcast, watch, Mutex, Semaphore};
use tokio::task::JoinSet;
use uuid::Uuid;

const MULTIPART_THRESHOLD_BYTES: u64 = 64 * 1024;
const PROGRESS_INTERVAL: Duration = Duration::from_millis(200);
const CHECKPOINT_EVERY_TICKS: u32 = 5;
const MAX_RETRIES: u32 = 5;
const RETRY_BASE_DELAY: Duration = Duration::from_millis(500);
const RETRY_MAX_DELAY: Duration = Duration::from_secs(15);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const READ_TIMEOUT: Duration = Duration::from_secs(30);
const DEFAULT_MAX_CONCURRENT: usize = 3;

#[derive(Debug, Clone)]
pub struct EngineConfig {
    pub max_concurrent_downloads: usize,
    pub speed_limit_bps: Option<u64>,
    /// Aturan per-host; host key di-lowercase saat dibaca.
    pub site_rules: HashMap<String, crate::store::SiteRule>,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            max_concurrent_downloads: DEFAULT_MAX_CONCURRENT,
            speed_limit_bps: None,
            site_rules: HashMap::new(),
        }
    }
}

/// Token bucket global: burst 1 detik, tahan perubahan limit tanpa tidur panjang.
struct SpeedLimiter {
    limit_bps: AtomicU64,
    bucket: Mutex<Bucket>,
}

struct Bucket {
    tokens: f64,
    updated: Instant,
}

impl SpeedLimiter {
    fn new(limit_bps: Option<u64>) -> Self {
        let limit = limit_bps.unwrap_or(0);
        Self {
            limit_bps: AtomicU64::new(limit),
            bucket: Mutex::new(Bucket {
                tokens: limit as f64,
                updated: Instant::now(),
            }),
        }
    }

    fn set_limit(&self, limit_bps: Option<u64>) {
        self.limit_bps
            .store(limit_bps.unwrap_or(0), Ordering::Relaxed);
    }

    async fn throttle(&self, bytes: usize) {
        if bytes == 0 {
            return;
        }
        let mut charged = false;
        loop {
            let limit = self.limit_bps.load(Ordering::Relaxed);
            if limit == 0 {
                return;
            }
            let wait = {
                let mut b = self.bucket.lock().await;
                let now = Instant::now();
                let elapsed = now.duration_since(b.updated).as_secs_f64();
                b.updated = now;
                let cap = limit as f64;
                if b.tokens < cap {
                    b.tokens = (b.tokens + elapsed * limit as f64).min(cap);
                }
                if !charged {
                    b.tokens -= bytes as f64;
                    charged = true;
                }
                if b.tokens >= 0.0 {
                    return;
                }
                Duration::from_secs_f64((-b.tokens) / limit as f64)
                    .min(Duration::from_secs(2))
            };
            tokio::time::sleep(wait).await;
        }
    }
}

/// Batas koneksi per-host. Cap diturunkan otomatis (dibagi dua, minimal 1)
/// saat server menolak koneksi tambahan (429/503); semua task ke host yang
/// sama berbagi limiter ini.
struct HostLimiter {
    state: std::sync::Mutex<HostLimitState>,
    notify: tokio::sync::Notify,
}

struct HostLimitState {
    cap: u8,
    active: u8,
}

struct HostPermit {
    limiter: Arc<HostLimiter>,
}

impl HostLimiter {
    fn new(cap: u8) -> Arc<Self> {
        Arc::new(Self {
            state: std::sync::Mutex::new(HostLimitState {
                cap: cap.max(1),
                active: 0,
            }),
            notify: tokio::sync::Notify::new(),
        })
    }

    async fn acquire(self: &Arc<Self>) -> HostPermit {
        loop {
            let notified = self.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            {
                let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                if st.active < st.cap {
                    st.active += 1;
                    return HostPermit {
                        limiter: Arc::clone(self),
                    };
                }
            }
            notified.await;
        }
    }

    fn lower(&self) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if st.cap > 1 {
            st.cap = (st.cap / 2).max(1);
            drop(st);
            self.notify.notify_waiters();
        }
    }

    fn cap(&self) -> u8 {
        self.state.lock().map(|s| s.cap).unwrap_or(1)
    }
}

impl Drop for HostPermit {
    fn drop(&mut self) {
        let mut st = self
            .limiter
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        st.active = st.active.saturating_sub(1);
        drop(st);
        self.limiter.notify.notify_waiters();
    }
}

fn host_key(url: &str) -> String {
    reqwest::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(|h| h.to_ascii_lowercase()))
        .unwrap_or_else(|| "default".to_string())
}

fn normalize_site_rules(
    rules: HashMap<String, crate::store::SiteRule>,
) -> HashMap<String, crate::store::SiteRule> {
    rules
        .into_iter()
        .filter_map(|(host, rule)| {
            let host = host.trim().to_ascii_lowercase();
            if host.is_empty() {
                None
            } else {
                Some((host, rule))
            }
        })
        .collect()
}

fn apply_site_rule(task: &mut DownloadTask, rules: &HashMap<String, crate::store::SiteRule>) {
    let Some(host) = reqwest::Url::parse(&task.url)
        .ok()
        .and_then(|u| u.host_str().map(|h| h.to_ascii_lowercase()))
    else {
        return;
    };
    let Some(rule) = rules.get(&host) else {
        return;
    };
    if let Some(ua) = rule
        .user_agent
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        task.user_agent = Some(ua.to_string());
    }
    if let Some(referrer) = rule
        .referrer
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        task.referrer = Some(referrer.to_string());
    }
    if let Some(conn) = rule.connections {
        task.connections = conn.clamp(1, 16);
    }
}

fn host_limiter_for(
    map: &Arc<std::sync::Mutex<HashMap<String, Arc<HostLimiter>>>>,
    url: &str,
    initial_cap: u8,
) -> Arc<HostLimiter> {
    let key = host_key(url);
    let mut guard = map.lock().unwrap_or_else(|e| e.into_inner());
    guard
        .entry(key)
        .or_insert_with(|| HostLimiter::new(initial_cap))
        .clone()
}

pub struct DownloadManager {
    client: std::sync::RwLock<Client>,
    event_tx: broadcast::Sender<DownloadEvent>,
    cancel_senders: Arc<Mutex<HashMap<Uuid, watch::Sender<bool>>>>,
    queue_semaphore: Arc<Semaphore>,
    speed_limiter: Arc<SpeedLimiter>,
    host_limiters: Arc<std::sync::Mutex<HashMap<String, Arc<HostLimiter>>>>,
    site_rules: Arc<std::sync::RwLock<HashMap<String, crate::store::SiteRule>>>,
}

impl Default for DownloadManager {
    fn default() -> Self {
        Self::new(EngineConfig::default())
    }
}

impl DownloadManager {
    pub fn new(config: EngineConfig) -> Self {
        let (event_tx, _) = broadcast::channel(256);
        let permits = config.max_concurrent_downloads.max(1);
        let client = build_base_client();
        Self {
            client: std::sync::RwLock::new(client),
            event_tx,
            cancel_senders: Arc::new(Mutex::new(HashMap::new())),
            queue_semaphore: Arc::new(Semaphore::new(permits)),
            speed_limiter: Arc::new(SpeedLimiter::new(config.speed_limit_bps)),
            host_limiters: Arc::new(std::sync::Mutex::new(HashMap::new())),
            site_rules: Arc::new(std::sync::RwLock::new(normalize_site_rules(config.site_rules))),
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<DownloadEvent> {
        self.event_tx.subscribe()
    }

    /// Client HTTP dibangun ulang setelah mode proxy berubah (Options → Proxy).
    pub fn rebuild_client(&self) {
        let fresh = build_base_client();
        if let Ok(mut g) = self.client.write() {
            *g = fresh;
        }
    }

    fn client(&self) -> Client {
        self.client.read().map(|g| g.clone()).unwrap_or_else(|_| build_base_client())
    }

    pub fn set_speed_limit(&self, limit_bps: Option<u64>) {
        self.speed_limiter.set_limit(limit_bps);
    }

    /// Ganti aturan per-host (mis. setelah user menyimpan Options).
    pub fn set_site_rules(&self, rules: HashMap<String, crate::store::SiteRule>) {
        if let Ok(mut g) = self.site_rules.write() {
            *g = normalize_site_rules(rules);
        }
    }

    /// Memulai atau melanjutkan unduhan di background task Tokio dengan antrean semaphore.
    /// Idempoten: memanggil ulang untuk task yang masih aktif tidak memulai duplikat.
    pub async fn start(&self, mut task: DownloadTask) -> Result<(), DownloadError> {
        let (cancel_tx, cancel_rx) = watch::channel(false);
        {
            let mut senders = self.cancel_senders.lock().await;
            if senders.contains_key(&task.id) {
                return Ok(());
            }
            senders.insert(task.id, cancel_tx);
        }

        if let Ok(rules) = self.site_rules.read() {
            apply_site_rule(&mut task, &rules);
        }

        let client = self.client();
        let event_tx = self.event_tx.clone();
        let cancel_senders = Arc::clone(&self.cancel_senders);
        let semaphore = Arc::clone(&self.queue_semaphore);
        let limiter = Arc::clone(&self.speed_limiter);
        let host_limiters = Arc::clone(&self.host_limiters);

        tokio::spawn(async move {
            let id = task.id;
            let _permit = match semaphore.acquire_owned().await {
                Ok(p) => p,
                Err(_) => return,
            };

            let result = run_task(
                &client,
                &mut task,
                &event_tx,
                cancel_rx,
                &limiter,
                &host_limiters,
            )
            .await;
            cancel_senders.lock().await.remove(&id);

            match result {
                Ok(()) => {
                    let _ = event_tx.send(DownloadEvent::Completed { id });
                }
                Err(DownloadError::Paused) => {
                    task.status = DownloadStatus::Paused;
                    let _ = event_tx.send(DownloadEvent::Paused { id, task });
                }
                Err(err) => {
                    let _ = event_tx.send(DownloadEvent::Failed {
                        id,
                        error: err.to_string(),
                    });
                }
            }
        });

        Ok(())
    }

    /// Menjeda unduhan yang sedang berjalan.
    pub async fn pause(&self, id: Uuid) -> Result<(), DownloadError> {
        let senders = self.cancel_senders.lock().await;
        let tx = senders.get(&id).ok_or(DownloadError::TaskNotFound(id))?;
        let _ = tx.send(true);
        Ok(())
    }

    pub async fn is_active(&self, id: Uuid) -> bool {
        self.cancel_senders.lock().await.contains_key(&id)
    }

    pub async fn active_count(&self) -> usize {
        self.cancel_senders.lock().await.len()
    }
}

/// Client dasar engine (UA CDM) dengan proxy aktif.
fn build_base_client() -> Client {
    crate::proxy::apply(
        Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .read_timeout(READ_TIMEOUT)
            .user_agent(concat!("CDM/", env!("CARGO_PKG_VERSION"))),
    )
    .build()
    .unwrap_or_else(|_| Client::new())
}

/// Client per-task: UA yang berhasil di probe + Referer halaman asal.
pub(crate) fn build_task_client(user_agent: &str, referrer: Option<&str>) -> Client {
    use reqwest::header::{HeaderMap, HeaderValue, REFERER};
    let mut default_headers = HeaderMap::new();
    if let Some(r) = referrer.map(str::trim).filter(|s| !s.is_empty()) {
        if let Ok(v) = HeaderValue::from_str(r) {
            default_headers.insert(REFERER, v);
        }
    }
    let mut builder = Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .read_timeout(READ_TIMEOUT)
        .user_agent(user_agent);
    if !default_headers.is_empty() {
        builder = builder.default_headers(default_headers);
    }
    crate::proxy::apply(builder)
        .build()
        .unwrap_or_else(|_| Client::new())
}

fn validator_differs(old: Option<&str>, new: Option<&str>) -> bool {
    matches!((old, new), (Some(a), Some(b)) if a != b)
}

fn segments_valid(segments: &[Segment], total: u64) -> bool {
    if segments.is_empty() {
        return false;
    }
    let mut expected = 0u64;
    for (i, s) in segments.iter().enumerate() {
        if s.index as usize != i || s.start != expected || s.end < s.start {
            return false;
        }
        let len = s.end - s.start + 1;
        if s.downloaded > len {
            return false;
        }
        expected = s.end + 1;
    }
    expected == total
}

fn retry_delay(attempt: u32) -> Duration {
    let factor = 1u64 << attempt.min(5);
    (RETRY_BASE_DELAY * factor as u32).min(RETRY_MAX_DELAY)
}

fn parse_content_range(value: &str) -> Option<(u64, u64, Option<u64>)> {
    let rest = value.trim().strip_prefix("bytes")?.trim_start();
    let (range, total) = rest.split_once('/')?;
    let (start, end) = range.trim().split_once('-')?;
    let start = start.trim().parse::<u64>().ok()?;
    let end = end.trim().parse::<u64>().ok()?;
    if end < start {
        return None;
    }
    let total = if total.trim() == "*" {
        None
    } else {
        Some(total.trim().parse::<u64>().ok()?)
    };
    Some((start, end, total))
}

/// Baca `Retry-After` dalam detik (format tanggal HTTP diabaikan).
fn retry_after_secs(headers: &reqwest::header::HeaderMap) -> Option<u64> {
    headers
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
}

async fn run_task(
    client: &Client,
    task: &mut DownloadTask,
    event_tx: &broadcast::Sender<DownloadEvent>,
    cancel_rx: watch::Receiver<bool>,
    limiter: &Arc<SpeedLimiter>,
    host_limiters: &Arc<std::sync::Mutex<HashMap<String, Arc<HostLimiter>>>>,
) -> Result<(), DownloadError> {
    let original_url = task.url.clone();
    let mirrors = std::mem::take(&mut task.mirrors);
    let mut candidates = vec![original_url.clone()];
    for m in &mirrors {
        let m = m.trim();
        if !m.is_empty() && !candidates.iter().any(|c| c == m) {
            candidates.push(m.to_string());
        }
    }
    let mut last_err: Option<DownloadError> = None;
    for (idx, cand) in candidates.iter().enumerate() {
        if *cancel_rx.borrow() {
            task.url = original_url;
            task.mirrors = mirrors;
            return Err(DownloadError::Paused);
        }
        task.url = cand.clone();
        match run_task_single(
            client,
            task,
            event_tx,
            cancel_rx.clone(),
            limiter,
            host_limiters,
        )
        .await
        {
            Ok(()) => {
                task.url = original_url;
                task.mirrors = mirrors;
                return Ok(());
            }
            Err(DownloadError::Paused) => {
                task.url = original_url;
                task.mirrors = mirrors;
                return Err(DownloadError::Paused);
            }
            Err(err) => {
                last_err = Some(err);
                if idx + 1 < candidates.len() {
                    task.status = DownloadStatus::Probing;
                }
            }
        }
    }
    task.url = original_url;
    task.mirrors = mirrors;
    Err(last_err.unwrap_or(DownloadError::Paused))
}

async fn run_task_single(
    client: &Client,
    task: &mut DownloadTask,
    event_tx: &broadcast::Sender<DownloadEvent>,
    cancel_rx: watch::Receiver<bool>,
    limiter: &Arc<SpeedLimiter>,
    host_limiters: &Arc<std::sync::Mutex<HashMap<String, Arc<HostLimiter>>>>,
) -> Result<(), DownloadError> {
    if *cancel_rx.borrow() {
        return Err(DownloadError::Paused);
    }
    if crate::hls::is_hls_url(&task.url) {
        return crate::hls::download_hls(task, event_tx, cancel_rx).await;
    }
    if crate::dash::is_dash_url(&task.url) {
        return crate::dash::download_dash(task, event_tx, cancel_rx).await;
    }

    task.status = DownloadStatus::Probing;
    // URL YouTube di-resolve dulu ke tautan media langsung (googlevideo).
    let source_url = if crate::youtube::is_youtube_url(&task.url) {
        let v = crate::youtube::resolve(client, &task.url, task.itag).await?;
        if task.filename.is_empty() {
            task.filename = v.filename.clone();
        }
        v.url
    } else {
        task.url.clone()
    };
    let probe = probe_url(
        client,
        &source_url,
        task.user_agent.as_deref(),
        task.referrer.as_deref(),
    )
    .await?;

    if *cancel_rx.borrow() {
        return Err(DownloadError::Paused);
    }

    // Pakai UA yang berhasil saat probe (UA ekstensi / fallback browser) untuk
    // semua permintaan segmen, plus Referer dari halaman asal.
    task.user_agent = Some(probe.user_agent.clone());
    let task_client = build_task_client(&probe.user_agent, task.referrer.as_deref());
    let client: &Client = &task_client;

    // Batas koneksi per-host: pakai cap yang sudah dipelajari untuk host ini.
    let host_limiter = host_limiter_for(host_limiters, &probe.final_url, task.connections);
    let learned_cap = host_limiter.cap();
    if learned_cap < task.connections {
        task.connections = learned_cap.max(1);
    }
    // Checksum yang diiklankan server dipakai otomatis bila user tidak set sendiri.
    if task.expected_checksum.is_none() {
        task.expected_checksum = probe.server_checksum.clone();
    }

    if task.filename.is_empty() {
        task.filename = probe.filename;
    }

    let part_path = task.part_path();
    let had_progress =
        task.downloaded_bytes > 0 || task.segments.iter().any(|s| s.downloaded > 0);
    let size_changed =
        matches!((task.total_bytes, probe.total_bytes), (Some(a), Some(b)) if a != b);
    let validator_changed = validator_differs(task.etag.as_deref(), probe.etag.as_deref())
        || validator_differs(task.last_modified.as_deref(), probe.last_modified.as_deref());
    if had_progress && (size_changed || validator_changed) {
        // File di server berubah: jangan campur byte lama dan baru.
        task.segments.clear();
        task.downloaded_bytes = 0;
        let _ = fs::remove_file(&part_path).await;
    }

    task.total_bytes = probe.total_bytes;
    task.etag = probe.etag.clone();
    task.last_modified = probe.last_modified.clone();
    task.status = DownloadStatus::Downloading;

    let _ = event_tx.send(DownloadEvent::Started {
        id: task.id,
        filename: task.filename.clone(),
        total_bytes: task.total_bytes,
    });

    if let Some(parent) = task.destination.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).await?;
        }
    }

    let total_known = probe.total_bytes;
    let use_multipart = matches!(
        (probe.total_bytes, probe.supports_range, task.connections),
        (Some(total), true, conns) if conns > 1 && total >= MULTIPART_THRESHOLD_BYTES
    );
    let validator = probe.etag.clone().or_else(|| probe.last_modified.clone());

    let mut seg_counters: Vec<Arc<AtomicU64>> = Vec::new();
    if use_multipart {
        let total = total_known.unwrap_or(0);
        if !segments_valid(&task.segments, total) {
            // 4x jumlah koneksi: antrean dinamis, koneksi cepat menyerap porsi
            // koneksi yang lambat/macet.
            let seg_count = (u16::from(task.connections) * 4).clamp(2, 255) as u8;
            task.segments = build_segments(total, seg_count);
        }
        // Validasi .cdmpart sebelum resume: kalau hilang/terpotong, jangan
        // biarkan set_len(total) membuat file sparse berisi nol yang terlihat selesai.
        let part_ok = matches!(fs::metadata(&part_path).await, Ok(meta) if meta.len() == total);
        if !part_ok {
            for seg in &mut task.segments {
                seg.downloaded = 0;
            }
            task.downloaded_bytes = 0;
            let _ = fs::remove_file(&part_path).await;
        }
        seg_counters = task
            .segments
            .iter()
            .map(|s| Arc::new(AtomicU64::new(s.downloaded)))
            .collect();
    } else if task.downloaded_bytes > 0 {
        let meta_len = fs::metadata(&part_path).await.map(|m| m.len()).unwrap_or(0);
        if meta_len < task.downloaded_bytes {
            task.downloaded_bytes = 0;
            let _ = fs::remove_file(&part_path).await;
        }
    }

    let downloaded_counter = Arc::new(AtomicU64::new(task.downloaded_bytes));

    let progress_handle = spawn_progress_reporter(
        task.id,
        task.total_bytes,
        Arc::clone(&downloaded_counter),
        task.segments.clone(),
        seg_counters.clone(),
        event_tx.clone(),
        cancel_rx.clone(),
    );

    let mut completed_multipart = use_multipart;
    let download_result = if use_multipart {
        match download_multipart(
            client,
            &probe.final_url,
            &part_path,
            total_known.unwrap_or(0),
            task.connections,
            &mut task.segments,
            &seg_counters,
            &downloaded_counter,
            &cancel_rx,
            limiter,
            &host_limiter,
            validator.as_deref(),
        )
        .await
        {
            Err(DownloadError::RangeIgnored(_)) => {
                // Server berhenti mendukung Range: ulangi bersih sebagai single-stream.
                completed_multipart = false;
                task.segments.clear();
                task.downloaded_bytes = 0;
                downloaded_counter.store(0, Ordering::Relaxed);
                let _ = fs::remove_file(&part_path).await;
                download_single(
                    client,
                    &probe.final_url,
                    &part_path,
                    &downloaded_counter,
                    &cancel_rx,
                    limiter,
                    &host_limiter,
                    total_known,
                    validator.as_deref(),
                )
                .await
            }
            other => other,
        }
    } else {
        download_single(
            client,
            &probe.final_url,
            &part_path,
            &downloaded_counter,
            &cancel_rx,
            limiter,
            &host_limiter,
            total_known,
            validator.as_deref(),
        )
        .await
    };

    progress_handle.abort();
    let final_bytes = downloaded_counter.load(Ordering::Relaxed);
    task.downloaded_bytes = final_bytes;
    download_result?;

    if let Some(total) = total_known {
        if final_bytes != total {
            return Err(DownloadError::ShortBody(format!(
                "{final_bytes} dari {total} byte"
            )));
        }
    }
    if completed_multipart && task.segments.iter().any(|s| !s.is_complete()) {
        return Err(DownloadError::ShortBody("segmen belum selesai".into()));
    }

    // Pastikan ukuran file final benar sebelum rename.
    if let (Some(total), Ok(meta)) = (total_known, fs::metadata(&part_path).await) {
        if meta.len() != total {
            if let Ok(f) = OpenOptions::new().write(true).open(&part_path).await {
                let _ = f.set_len(total).await;
            }
        }
    }

    // Verifikasi checksum (SHA-256 / MD5) bila user/ekstensi/server memberikannya.
    if let Some(expected) = task.expected_checksum.as_deref() {
        if let Some((algo, want)) = crate::checksum::parse_expected(expected) {
            let actual = match algo {
                crate::checksum::ChecksumAlgo::Sha256 => {
                    crate::checksum::sha256_file(&part_path).await?
                }
                crate::checksum::ChecksumAlgo::Md5 => {
                    crate::checksum::md5_file(&part_path).await?
                }
            };
            if !actual.eq_ignore_ascii_case(&want) {
                return Err(DownloadError::ChecksumMismatch(format!(
                    "diharapkan {want}, aktual {actual}"
                )));
            }
        }
    }

    fs::rename(&part_path, &task.destination).await?;
    task.status = DownloadStatus::Completed;
    Ok(())
}

struct QueueSlot {
    start: u64,
    end: u64,
    idx: usize,
    counter: Arc<AtomicU64>,
}

#[allow(clippy::too_many_arguments)]
async fn download_multipart(
    client: &Client,
    url: &str,
    part_path: &Path,
    total_bytes: u64,
    workers: u8,
    segments: &mut [Segment],
    seg_counters: &[Arc<AtomicU64>],
    counter: &Arc<AtomicU64>,
    cancel_rx: &watch::Receiver<bool>,
    limiter: &Arc<SpeedLimiter>,
    host_limiter: &Arc<HostLimiter>,
    validator: Option<&str>,
) -> Result<(), DownloadError> {
    let file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(part_path)
        .await?;
    file.set_len(total_bytes).await?;
    drop(file);

    // Antrean kerja dinamis: tiap worker mengambil potongan berikutnya yang
    // belum selesai. Karena segmen dipecah 4x jumlah koneksi, koneksi yang
    // lebih cepat otomatis menyerap porsi koneksi yang lambat/macet.
    let slots: Arc<Vec<QueueSlot>> = Arc::new(
        segments
            .iter()
            .enumerate()
            .filter(|(_, s)| !s.is_complete())
            .map(|(idx, s)| QueueSlot {
                start: s.start,
                end: s.end,
                idx,
                counter: Arc::clone(&seg_counters[idx]),
            })
            .collect(),
    );
    if slots.is_empty() {
        return Ok(());
    }
    let next_slot = Arc::new(AtomicUsize::new(0));
    let worker_count = usize::from(workers.max(1)).min(slots.len());
    let mut join_set = JoinSet::new();

    for _ in 0..worker_count {
        let client = client.clone();
        let url = url.to_string();
        let path = part_path.to_path_buf();
        let slots = Arc::clone(&slots);
        let next_slot = Arc::clone(&next_slot);
        let total_counter = Arc::clone(counter);
        let mut cancel_rx = cancel_rx.clone();
        let limiter = Arc::clone(limiter);
        let host_limiter = Arc::clone(host_limiter);
        let validator = validator.map(str::to_string);

        join_set.spawn(async move {
            loop {
                let slot_i = next_slot.fetch_add(1, Ordering::Relaxed);
                let Some(slot) = slots.get(slot_i) else {
                    return Ok(());
                };
                let mut attempt: u32 = 0;
                loop {
                    if *cancel_rx.borrow() {
                        return Err(DownloadError::Paused);
                    }
                    let downloaded = slot.counter.load(Ordering::Relaxed);
                    if slot.start + downloaded > slot.end {
                        break;
                    }
                    let attempt_seg = Segment {
                        index: slot.idx as u8,
                        start: slot.start,
                        end: slot.end,
                        downloaded,
                    };
                    let res = download_segment(
                        &client,
                        &url,
                        &path,
                        attempt_seg,
                        &slot.counter,
                        &total_counter,
                        &mut cancel_rx,
                        &limiter,
                        &host_limiter,
                        validator.as_deref(),
                        total_bytes,
                    )
                    .await;
                    let res = match res {
                        Ok(()) if slot.start + slot.counter.load(Ordering::Relaxed) <= slot.end => {
                            // Body habis sebelum segmen penuh: putus, retry.
                            Err(DownloadError::ShortBody(format!("segmen {}", slot.idx)))
                        }
                        other => other,
                    };
                    match res {
                        Ok(()) => break,
                        Err(err) if is_retryable(&err) && attempt < MAX_RETRIES => {
                            let delay = match &err {
                                DownloadError::RetryAfter(s) => {
                                    Duration::from_secs((*s).min(60))
                                }
                                _ => retry_delay(attempt),
                            };
                            attempt += 1;
                            tokio::select! {
                                _ = tokio::time::sleep(delay) => {}
                                _ = cancel_rx.changed() => {
                                    if *cancel_rx.borrow() {
                                        return Err(DownloadError::Paused);
                                    }
                                }
                            }
                        }
                        Err(err) => return Err(err),
                    }
                }
            }
        });
    }

    let mut final_res = Ok(());
    while let Some(res) = join_set.join_next().await {
        match res {
            Ok(Ok(())) => {}
            Ok(Err(err)) => {
                if final_res.is_ok() {
                    final_res = Err(err);
                }
                join_set.abort_all();
            }
            Err(join_err) => {
                if final_res.is_ok() {
                    final_res = Err(DownloadError::Io(std::io::Error::other(join_err)));
                }
                join_set.abort_all();
            }
        }
    }

    for (seg, seg_counter) in segments.iter_mut().zip(seg_counters.iter()) {
        seg.downloaded = seg_counter.load(Ordering::Relaxed);
    }

    final_res
}

#[allow(clippy::too_many_arguments)]
async fn download_segment(
    client: &Client,
    url: &str,
    part_path: &Path,
    segment: Segment,
    seg_counter: &AtomicU64,
    total_counter: &AtomicU64,
    cancel_rx: &mut watch::Receiver<bool>,
    limiter: &SpeedLimiter,
    host_limiter: &Arc<HostLimiter>,
    validator: Option<&str>,
    expected_total: u64,
) -> Result<(), DownloadError> {
    let start = segment.remaining_start();
    if start > segment.end {
        return Ok(());
    }
    let _host_permit = host_limiter.acquire().await;
    if *cancel_rx.borrow() {
        return Err(DownloadError::Paused);
    }
    let expected = segment.end - start + 1;
    let mut req = client
        .get(url)
        .header(RANGE, format!("bytes={start}-{}", segment.end));
    if let Some(v) = validator {
        req = req.header(IF_RANGE, v);
    }
    let mut resp = req.send().await?;
    let status = resp.status();
    if matches!(status.as_u16(), 429 | 503) {
        // Server menolak koneksi tambahan: turunkan cap host untuk semua worker.
        host_limiter.lower();
    }
    if matches!(status.as_u16(), 408 | 429 | 503) {
        if let Some(secs) = retry_after_secs(resp.headers()) {
            return Err(DownloadError::RetryAfter(secs));
        }
    }
    if status == StatusCode::OK {
        // Server menolak Range (If-Range bisa jadi sebabnya): ulangi sebagai
        // single-stream dari nol. Jika file memang berubah, byte baru tetap benar.
        return Err(DownloadError::RangeIgnored(format!(
            "segmen {}",
            segment.index
        )));
    }
    // Wajib 206: server yang mengabaikan Range (200) akan menulis seluruh body
    // di offset segmen dan merusak file.
    if status != StatusCode::PARTIAL_CONTENT {
        return Err(DownloadError::UnexpectedStatus(status));
    }
    if let Some(cr) = resp.headers().get(CONTENT_RANGE).and_then(|v| v.to_str().ok()) {
        let (r_start, r_end, r_total) =
            parse_content_range(cr).ok_or_else(|| DownloadError::BadRange(cr.to_string()))?;
        if r_start != start {
            return Err(DownloadError::BadRange(format!(
                "mulai {} bukan {}",
                r_start, start
            )));
        }
        if r_end > segment.end {
            return Err(DownloadError::BadRange(format!(
                "akhir {} melebihi {}",
                r_end, segment.end
            )));
        }
        if let Some(t) = r_total {
            if t != expected_total {
                return Err(DownloadError::FileChanged(format!(
                    "ukuran berubah {} -> {}",
                    expected_total, t
                )));
            }
        }
    }

    let mut file = OpenOptions::new().write(true).open(part_path).await?;
    file.seek(SeekFrom::Start(start)).await?;

    let mut written = 0u64;
    loop {
        if *cancel_rx.borrow() {
            file.flush().await?;
            return Err(DownloadError::Paused);
        }
        if written >= expected {
            break;
        }

        tokio::select! {
            _ = cancel_rx.changed() => {
                if *cancel_rx.borrow() {
                    file.flush().await?;
                    return Err(DownloadError::Paused);
                }
            }
            chunk_res = resp.chunk() => {
                match chunk_res? {
                    Some(mut bytes) => {
                        let left = (expected - written) as usize;
                        if bytes.len() > left {
                            bytes.truncate(left);
                        }
                        limiter.throttle(bytes.len()).await;
                        file.write_all(&bytes).await?;
                        let len = bytes.len() as u64;
                        written += len;
                        seg_counter.fetch_add(len, Ordering::Relaxed);
                        total_counter.fetch_add(len, Ordering::Relaxed);
                    }
                    None => break,
                }
            }
        }
    }

    file.flush().await?;
    if written < expected {
        return Err(DownloadError::ShortBody(format!(
            "segmen {}: {} dari {} byte",
            segment.index, written, expected
        )));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn download_single(
    client: &Client,
    url: &str,
    part_path: &Path,
    counter: &Arc<AtomicU64>,
    cancel_rx: &watch::Receiver<bool>,
    limiter: &Arc<SpeedLimiter>,
    host_limiter: &Arc<HostLimiter>,
    total: Option<u64>,
    validator: Option<&str>,
) -> Result<(), DownloadError> {
    let mut attempt: u32 = 0;
    let mut cancel_wait = cancel_rx.clone();
    loop {
        match download_single_attempt(
            client,
            url,
            part_path,
            counter,
            cancel_rx,
            limiter,
            host_limiter,
            total,
            validator,
        )
        .await
        {
            Ok(()) => return Ok(()),
            Err(err) if is_retryable(&err) && attempt < MAX_RETRIES => {
                let delay = match &err {
                    DownloadError::RetryAfter(s) => Duration::from_secs((*s).min(60)),
                    _ => retry_delay(attempt),
                };
                attempt += 1;
                tokio::select! {
                    _ = tokio::time::sleep(delay) => {}
                    _ = cancel_wait.changed() => {
                        if *cancel_wait.borrow() {
                            return Err(DownloadError::Paused);
                        }
                    }
                }
            }
            Err(err) => return Err(err),
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn download_single_attempt(
    client: &Client,
    url: &str,
    part_path: &Path,
    counter: &Arc<AtomicU64>,
    cancel_rx: &watch::Receiver<bool>,
    limiter: &Arc<SpeedLimiter>,
    host_limiter: &Arc<HostLimiter>,
    total: Option<u64>,
    validator: Option<&str>,
) -> Result<(), DownloadError> {
    let _host_permit = host_limiter.acquire().await;
    if *cancel_rx.borrow() {
        return Err(DownloadError::Paused);
    }
    let already = counter.load(Ordering::Relaxed);
    let mut req = client.get(url);
    // Resume single-stream: minta sisa byte dari offset terakhir.
    if already > 0 {
        req = req.header(RANGE, format!("bytes={already}-"));
        if let Some(v) = validator {
            req = req.header(IF_RANGE, v);
        }
    }
    let mut resp = req.send().await?;
    let status = resp.status();

    if matches!(status.as_u16(), 408 | 429 | 503) {
        if matches!(status.as_u16(), 429 | 503) {
            host_limiter.lower();
        }
        if let Some(secs) = retry_after_secs(resp.headers()) {
            return Err(DownloadError::RetryAfter(secs));
        }
    }
    if status == StatusCode::RANGE_NOT_SATISFIABLE && already > 0 && total == Some(already) {
        return Ok(());
    }
    if !status.is_success() {
        return Err(DownloadError::UnexpectedStatus(status));
    }

    let resume_ok = already > 0 && status == StatusCode::PARTIAL_CONTENT;
    if resume_ok {
        if let Some(cr) = resp.headers().get(CONTENT_RANGE).and_then(|v| v.to_str().ok()) {
            let (start, _end, range_total) = parse_content_range(cr)
                .ok_or_else(|| DownloadError::BadRange(cr.to_string()))?;
            if start != already {
                return Err(DownloadError::BadRange(format!(
                    "mulai {} bukan {}",
                    start, already
                )));
            }
            if let (Some(t), Some(exp)) = (range_total, total) {
                if t != exp {
                    return Err(DownloadError::FileChanged(format!(
                        "ukuran berubah {} -> {}",
                        exp, t
                    )));
                }
            }
        }
    }
    if already > 0 && !resume_ok {
        // Server mengabaikan Range (atau validator tidak dikirim): mulai dari nol.
        counter.store(0, Ordering::Relaxed);
    }
    let offset = if resume_ok { already } else { 0 };

    let mut file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(!resume_ok)
        .open(part_path)
        .await?;
    if resume_ok {
        file.seek(SeekFrom::Start(already)).await?;
        file.set_len(already).await?;
    }

    let expected_remaining = total.map(|t| t.saturating_sub(offset));
    let mut written = 0u64;
    let mut cancel_rx = cancel_rx.clone();
    loop {
        if *cancel_rx.borrow() {
            file.flush().await?;
            return Err(DownloadError::Paused);
        }
        if let Some(exp) = expected_remaining {
            if written >= exp {
                break;
            }
        }

        tokio::select! {
            _ = cancel_rx.changed() => {
                if *cancel_rx.borrow() {
                    file.flush().await?;
                    return Err(DownloadError::Paused);
                }
            }
            chunk_res = resp.chunk() => {
                match chunk_res? {
                    Some(mut bytes) => {
                        if let Some(exp) = expected_remaining {
                            let left = (exp - written) as usize;
                            if bytes.len() > left {
                                bytes.truncate(left);
                            }
                        }
                        if bytes.is_empty() {
                            break;
                        }
                        limiter.throttle(bytes.len()).await;
                        file.write_all(&bytes).await?;
                        let len = bytes.len() as u64;
                        written += len;
                        counter.fetch_add(len, Ordering::Relaxed);
                    }
                    None => break,
                }
            }
        }
    }

    file.flush().await?;
    if let Some(exp) = expected_remaining {
        if written < exp {
            return Err(DownloadError::ShortBody(format!(
                "{} dari {} byte",
                written, exp
            )));
        }
    }
    Ok(())
}

/// Error yang layak di-retry: jaringan, timeout, body terpotong, dan status 5xx/429.
/// `Paused`, `FileChanged`, `BadRange`, `RangeIgnored`, dan 4xx lain tidak di-retry.
fn is_retryable(err: &DownloadError) -> bool {
    match err {
        DownloadError::Http(e) => !e.is_builder() && !e.is_redirect(),
        DownloadError::Io(e) => matches!(
            e.kind(),
            std::io::ErrorKind::Interrupted
                | std::io::ErrorKind::TimedOut
                | std::io::ErrorKind::WouldBlock
        ),
        DownloadError::UnexpectedStatus(status) => {
            status.is_server_error() || matches!(status.as_u16(), 408 | 425 | 429)
        }
        DownloadError::ShortBody(_) => true,
        DownloadError::RetryAfter(_) => true,
        DownloadError::Paused
        | DownloadError::TaskNotFound(_)
        | DownloadError::Youtube(_)
        | DownloadError::FileChanged(_)
        | DownloadError::BadRange(_)
        | DownloadError::RangeIgnored(_)
        | DownloadError::ChecksumMismatch(_)
        | DownloadError::Unsupported(_) => false,
    }
}

fn spawn_progress_reporter(
    id: Uuid,
    total_bytes: Option<u64>,
    counter: Arc<AtomicU64>,
    segments: Vec<Segment>,
    seg_counters: Vec<Arc<AtomicU64>>,
    event_tx: broadcast::Sender<DownloadEvent>,
    cancel_rx: watch::Receiver<bool>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(PROGRESS_INTERVAL);
        let mut last_bytes = counter.load(Ordering::Relaxed);
        let mut last_time = Instant::now();
        let mut ticks: u32 = 0;

        loop {
            interval.tick().await;
            if *cancel_rx.borrow() {
                break;
            }

            let current_bytes = counter.load(Ordering::Relaxed);
            let now = Instant::now();
            let elapsed = now.duration_since(last_time).as_secs_f64();
            let delta = current_bytes.saturating_sub(last_bytes);
            let speed_bps = if elapsed > 0.0 {
                (delta as f64 / elapsed) as u64
            } else {
                0
            };

            last_bytes = current_bytes;
            last_time = now;

            let _ = event_tx.send(DownloadEvent::Progress {
                id,
                downloaded_bytes: current_bytes,
                total_bytes,
                speed_bps,
            });

            // Checkpoint berkala agar tasks.json tidak basi saat crash.
            ticks += 1;
            if ticks % CHECKPOINT_EVERY_TICKS == 0 {
                let snap: Vec<Segment> = segments
                    .iter()
                    .enumerate()
                    .map(|(i, seg)| {
                        let mut s = seg.clone();
                        if let Some(c) = seg_counters.get(i) {
                            s.downloaded = c.load(Ordering::Relaxed);
                        }
                        s
                    })
                    .collect();
                let _ = event_tx.send(DownloadEvent::Checkpoint {
                    id,
                    downloaded_bytes: current_bytes,
                    segments: snap,
                });
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_content_range() {
        assert_eq!(parse_content_range("bytes 0-0/100"), Some((0, 0, Some(100))));
        assert_eq!(parse_content_range("bytes 10-19/*"), Some((10, 19, None)));
        assert_eq!(parse_content_range("garbage"), None);
        assert_eq!(parse_content_range("bytes 9-3/10"), None);
    }

    #[test]
    fn validates_segments() {
        let segs = build_segments(1000, 3);
        assert!(segments_valid(&segs, 1000));
        let mut bad = segs.clone();
        bad[1].downloaded = 100_000;
        assert!(!segments_valid(&bad, 1000));
        let mut gap = segs.clone();
        gap[1].start += 1;
        assert!(!segments_valid(&gap, 1000));
        assert!(!segments_valid(&segs, 999));
    }

    #[test]
    fn backoff_is_capped() {
        assert_eq!(retry_delay(0), Duration::from_millis(500));
        assert_eq!(retry_delay(1), Duration::from_millis(1000));
        assert_eq!(retry_delay(20), RETRY_MAX_DELAY);
    }

    #[tokio::test]
    async fn host_limiter_caps_and_lowers() {
        let l = HostLimiter::new(4);
        assert_eq!(l.cap(), 4);
        let p1 = l.acquire().await;
        let p2 = l.acquire().await;
        assert_eq!(l.state.lock().unwrap().active, 2);
        l.lower();
        assert_eq!(l.cap(), 2);
        l.lower();
        assert_eq!(l.cap(), 1);
        l.lower();
        assert_eq!(l.cap(), 1);
        drop(p1);
        drop(p2);
        assert_eq!(l.state.lock().unwrap().active, 0);
    }

    #[tokio::test]
    async fn engine_uses_task_fallback_ua_and_referer() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        const BODY: &[u8] = b"0123456789abcdef";
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = Vec::new();
                let mut tmp = [0u8; 1024];
                loop {
                    let n = match sock.read(&mut tmp).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => n,
                    };
                    buf.extend_from_slice(&tmp[..n]);
                    if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                        break;
                    }
                }
                let text = String::from_utf8_lossy(&buf).to_string();
                let lower = text.to_ascii_lowercase();
                let allowed = lower.contains("user-agent: mozilla/5.0")
                    && lower.contains("referer: https://origin.example/page");
                let mut start = 0usize;
                let mut end = BODY.len() - 1;
                let mut ranged = false;
                if let Some(pos) = lower.find("range: bytes=") {
                    let spec = text[pos + "range: bytes=".len()..]
                        .lines()
                        .next()
                        .unwrap_or("")
                        .trim();
                    if let Some((a, b)) = spec.split_once('-') {
                        if let Ok(s) = a.trim().parse::<usize>() {
                            start = s.min(BODY.len() - 1);
                            if let Ok(e) = b.trim().parse::<usize>() {
                                end = e.min(BODY.len() - 1);
                            }
                            ranged = true;
                        }
                    }
                }
                let head = if !allowed {
                    "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string()
                } else if ranged {
                    format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{end}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        BODY.len(),
                        end - start + 1
                    )
                } else {
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        BODY.len()
                    )
                };
                let _ = sock.write_all(head.as_bytes()).await;
                if allowed {
                    let _ = sock.write_all(&BODY[start..=end]).await;
                }
                let _ = sock.shutdown().await;
            }
        });

        let manager = DownloadManager::new(EngineConfig::default());
        let dir = std::env::temp_dir().join(format!("cdm-ua-test-{}", Uuid::new_v4()));
        let dest = dir.join("file.bin");
        let mut task = DownloadTask::new(format!("http://{addr}/file.bin"), "file.bin", dest.clone());
        task.connections = 1;
        task.user_agent = Some("SomeExtensionUA/1".to_string());
        task.referrer = Some("https://origin.example/page".to_string());

        let mut rx = manager.subscribe();
        manager.start(task).await.unwrap();
        let outcome = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                match rx.recv().await {
                    Ok(DownloadEvent::Completed { .. }) => break Ok(()),
                    Ok(DownloadEvent::Failed { error, .. }) => break Err(error),
                    Ok(_) => {}
                    Err(_) => break Err("event stream closed".to_string()),
                }
            }
        })
        .await
        .expect("download timed out");
        assert_eq!(outcome, Ok(()));
        let data = fs::read(&dest).await.unwrap();
        assert_eq!(data, BODY);
        let _ = fs::remove_dir_all(&dir).await;
        server.abort();
    }

    #[tokio::test]
    async fn dash_vod_segment_template_downloads_with_init() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        const MPD: &str = r#"<?xml version="1.0"?>
<MPD type="static" mediaPresentationDuration="PT8S">
  <Period>
    <AdaptationSet contentType="video" mimeType="video/mp4">
      <Representation id="v1" bandwidth="1000000" mimeType="video/mp4">
        <BaseURL>video/</BaseURL>
        <SegmentTemplate timescale="1000" initialization="init-$RepresentationID$.mp4" media="chunk-$Number$-$Time$.m4s" startNumber="1">
          <SegmentTimeline>
            <S t="0" d="4000"/>
            <S t="4000" d="4000"/>
          </SegmentTimeline>
        </SegmentTemplate>
      </Representation>
    </AdaptationSet>
  </Period>
</MPD>"#;
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut tmp = [0u8; 1024];
                    loop {
                        let n = match sock.read(&mut tmp).await {
                            Ok(0) | Err(_) => break,
                            Ok(n) => n,
                        };
                        buf.extend_from_slice(&tmp[..n]);
                        if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                            break;
                        }
                    }
                    let text = String::from_utf8_lossy(&buf);
                    let path = text
                        .lines()
                        .next()
                        .and_then(|l| l.split_whitespace().nth(1))
                        .unwrap_or("/");
                    let body: &[u8] = match path {
                        "/stream.mpd" => MPD.as_bytes(),
                        "/video/init-v1.mp4" => b"INIT",
                        "/video/chunk-1-0.m4s" => b"C1",
                        "/video/chunk-2-4000.m4s" => b"C2",
                        _ => b"",
                    };
                    let status = if body.is_empty() { "404 Not Found" } else { "200 OK" };
                    let head = format!(
                        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = sock.write_all(head.as_bytes()).await;
                    let _ = sock.write_all(body).await;
                    let _ = sock.shutdown().await;
                });
            }
        });

        let manager = DownloadManager::new(EngineConfig::default());
        let dir = std::env::temp_dir().join(format!("cdm-dash-test-{}", Uuid::new_v4()));
        let dest = dir.join("stream.mpd");
        let mut task = DownloadTask::new(
            format!("http://{addr}/stream.mpd"),
            "stream.mpd",
            dest.clone(),
        );
        task.connections = 1;
        let mut rx = manager.subscribe();
        manager.start(task).await.unwrap();
        let outcome = tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                match rx.recv().await {
                    Ok(DownloadEvent::Completed { .. }) => break Ok(()),
                    Ok(DownloadEvent::Failed { error, .. }) => break Err(error),
                    Ok(_) => {}
                    Err(_) => break Err("event stream closed".to_string()),
                }
            }
        })
        .await
        .expect("download timed out");
        assert_eq!(outcome, Ok(()));
        let data = fs::read(dir.join("stream.mp4")).await.unwrap();
        assert_eq!(data, b"INITC1C2");
        let _ = fs::remove_dir_all(&dir).await;
        server.abort();
    }

    #[tokio::test]
    async fn hls_vod_master_playlist_downloads_to_ts() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut tmp = [0u8; 1024];
                    loop {
                        let n = match sock.read(&mut tmp).await {
                            Ok(0) | Err(_) => break,
                            Ok(n) => n,
                        };
                        buf.extend_from_slice(&tmp[..n]);
                        if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                            break;
                        }
                    }
                    let text = String::from_utf8_lossy(&buf);
                    let path = text
                        .lines()
                        .next()
                        .and_then(|l| l.split_whitespace().nth(1))
                        .unwrap_or("/");
                    let body: &[u8] = match path {
                        "/master.m3u8" => {
                            b"#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=500000\nlow.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=1500000\nhigh.m3u8\n"
                        }
                        "/high.m3u8" => {
                            b"#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXTINF:4.0,\ns0.ts\n#EXTINF:4.0,\ns1.ts\n#EXTINF:4.0,\ns2.ts\n#EXT-X-ENDLIST\n"
                        }
                        "/s0.ts" => b"AAA",
                        "/s1.ts" => b"BBBB",
                        "/s2.ts" => b"CC",
                        _ => b"not found",
                    };
                    let status = if path == "/master.m3u8"
                        || path == "/high.m3u8"
                        || path.ends_with(".ts")
                    {
                        "200 OK"
                    } else {
                        "404 Not Found"
                    };
                    let head = format!(
                        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = sock.write_all(head.as_bytes()).await;
                    let _ = sock.write_all(body).await;
                    let _ = sock.shutdown().await;
                });
            }
        });

        let manager = DownloadManager::new(EngineConfig::default());
        let dir = std::env::temp_dir().join(format!("cdm-hls-test-{}", Uuid::new_v4()));
        let dest = dir.join("stream.m3u8");
        let mut task = DownloadTask::new(
            format!("http://{addr}/master.m3u8"),
            "stream.m3u8",
            dest.clone(),
        );
        task.connections = 1;
        let mut rx = manager.subscribe();
        manager.start(task).await.unwrap();
        let outcome = tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                match rx.recv().await {
                    Ok(DownloadEvent::Completed { .. }) => break Ok(()),
                    Ok(DownloadEvent::Failed { error, .. }) => break Err(error),
                    Ok(_) => {}
                    Err(_) => break Err("event stream closed".to_string()),
                }
            }
        })
        .await
        .expect("download timed out");
        assert_eq!(outcome, Ok(()));
        let out = dir.join("stream.ts");
        let data = fs::read(&out).await.unwrap();
        assert_eq!(data, b"AAABBBBCC");
        let _ = fs::remove_dir_all(&dir).await;
        server.abort();
    }

    #[tokio::test]
    async fn mirror_fallback_downloads_from_second_url() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        const BODY: &[u8] = b"mirror-body-data";
        let bad = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let bad_addr = bad.local_addr().unwrap();
        let bad_server = tokio::spawn(async move {
            while let Ok((mut sock, _)) = bad.accept().await {
                let mut tmp = [0u8; 1024];
                let _ = sock.read(&mut tmp).await;
                let _ = sock
                    .write_all(b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                    .await;
                let _ = sock.shutdown().await;
            }
        });
        let good = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let good_addr = good.local_addr().unwrap();
        let good_server = tokio::spawn(async move {
            while let Ok((mut sock, _)) = good.accept().await {
                let mut buf = Vec::new();
                let mut tmp = [0u8; 1024];
                loop {
                    let n = match sock.read(&mut tmp).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => n,
                    };
                    buf.extend_from_slice(&tmp[..n]);
                    if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                        break;
                    }
                }
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    BODY.len()
                );
                let _ = sock.write_all(head.as_bytes()).await;
                let _ = sock.write_all(BODY).await;
                let _ = sock.shutdown().await;
            }
        });

        let manager = DownloadManager::new(EngineConfig::default());
        let dir = std::env::temp_dir().join(format!("cdm-mirror-test-{}", Uuid::new_v4()));
        let dest = dir.join("mirror.bin");
        let mut task = DownloadTask::new(
            format!("http://{bad_addr}/mirror.bin"),
            "mirror.bin",
            dest.clone(),
        );
        task.connections = 1;
        task.mirrors = vec![format!("http://{good_addr}/mirror.bin")];

        let mut rx = manager.subscribe();
        manager.start(task).await.unwrap();
        let outcome = tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                match rx.recv().await {
                    Ok(DownloadEvent::Completed { .. }) => break Ok(()),
                    Ok(DownloadEvent::Failed { error, .. }) => break Err(error),
                    Ok(_) => {}
                    Err(_) => break Err("event stream closed".to_string()),
                }
            }
        })
        .await
        .expect("download timed out");
        assert_eq!(outcome, Ok(()));
        let data = fs::read(&dest).await.unwrap();
        assert_eq!(data, BODY);
        let _ = fs::remove_dir_all(&dir).await;
        bad_server.abort();
        good_server.abort();
    }

    #[tokio::test]
    async fn site_rule_applies_to_matching_host() {
        use crate::store::SiteRule;
        let mut rules = HashMap::new();
        rules.insert(
            "example.com".to_string(),
            SiteRule {
                user_agent: Some("CustomUA/1".into()),
                referrer: Some("https://ref.example/".into()),
                connections: Some(32),
            },
        );
        let rules = normalize_site_rules(rules);
        let mut task = DownloadTask::new(
            "https://EXAMPLE.com/file.bin",
            "file.bin",
            std::env::temp_dir().join("x.bin"),
        );
        apply_site_rule(&mut task, &rules);
        assert_eq!(task.user_agent.as_deref(), Some("CustomUA/1"));
        assert_eq!(task.referrer.as_deref(), Some("https://ref.example/"));
        assert_eq!(task.connections, 16);

        let mut other = DownloadTask::new(
            "https://other.example/file.bin",
            "file.bin",
            std::env::temp_dir().join("x.bin"),
        );
        other.connections = 3;
        apply_site_rule(&mut other, &rules);
        assert!(other.user_agent.is_none());
        assert!(other.referrer.is_none());
        assert_eq!(other.connections, 3);
    }

    #[tokio::test]
    async fn multipart_dynamic_queue_downloads_correctly() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let body: Arc<Vec<u8>> = Arc::new((0..200_000u32).map(|i| (i % 251) as u8).collect());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let body_srv = Arc::clone(&body);
        let server = tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let body = Arc::clone(&body_srv);
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut tmp = [0u8; 1024];
                    loop {
                        let n = match sock.read(&mut tmp).await {
                            Ok(0) | Err(_) => break,
                            Ok(n) => n,
                        };
                        buf.extend_from_slice(&tmp[..n]);
                        if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                            break;
                        }
                    }
                    let text = String::from_utf8_lossy(&buf).to_string();
                    let lower = text.to_ascii_lowercase();
                    let mut start = 0usize;
                    let mut end = body.len() - 1;
                    let mut ranged = false;
                    if let Some(pos) = lower.find("range: bytes=") {
                        let spec = text[pos + "range: bytes=".len()..]
                            .lines()
                            .next()
                            .unwrap_or("")
                            .trim();
                        if let Some((a, b)) = spec.split_once('-') {
                            if let Ok(s) = a.trim().parse::<usize>() {
                                start = s.min(body.len() - 1);
                                if let Ok(e) = b.trim().parse::<usize>() {
                                    end = e.min(body.len() - 1);
                                }
                                ranged = true;
                            }
                        }
                    }
                    let head = if ranged {
                        format!(
                            "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{end}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len(),
                            end - start + 1
                        )
                    } else {
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        )
                    };
                    let _ = sock.write_all(head.as_bytes()).await;
                    let _ = sock.write_all(&body[start..=end]).await;
                    let _ = sock.shutdown().await;
                });
            }
        });

        let manager = DownloadManager::new(EngineConfig::default());
        let dir = std::env::temp_dir().join(format!("cdm-queue-test-{}", Uuid::new_v4()));
        let dest = dir.join("queue.bin");
        let mut task = DownloadTask::new(format!("http://{addr}/queue.bin"), "queue.bin", dest.clone());
        task.connections = 4;

        let mut rx = manager.subscribe();
        manager.start(task).await.unwrap();
        let outcome = tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                match rx.recv().await {
                    Ok(DownloadEvent::Completed { .. }) => break Ok(()),
                    Ok(DownloadEvent::Failed { error, .. }) => break Err(error),
                    Ok(_) => {}
                    Err(_) => break Err("event stream closed".to_string()),
                }
            }
        })
        .await
        .expect("download timed out");
        assert_eq!(outcome, Ok(()));
        let data = fs::read(&dest).await.unwrap();
        assert_eq!(data.len(), body.len());
        assert!(data == *body);
        let _ = fs::remove_dir_all(&dir).await;
        server.abort();
    }
}
