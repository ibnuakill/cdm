use crate::error::DownloadError;
use crate::model::{build_segments, DownloadEvent, DownloadStatus, DownloadTask, Segment};
use crate::probe::probe_url;
use reqwest::header::RANGE;
use reqwest::{Client, StatusCode};
use std::collections::HashMap;
use std::io::SeekFrom;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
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
const MAX_SEGMENT_RETRIES: u32 = 3;
const RETRY_BASE_DELAY: Duration = Duration::from_millis(500);
const DEFAULT_MAX_CONCURRENT: usize = 3;

#[derive(Debug, Clone)]
pub struct EngineConfig {
    pub max_concurrent_downloads: usize,
    pub speed_limit_bps: Option<u64>,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            max_concurrent_downloads: DEFAULT_MAX_CONCURRENT,
            speed_limit_bps: None,
        }
    }
}

/// Token-bucket sederhana untuk membatasi kecepatan unduhan global (0 = tanpa batas).
struct SpeedLimiter {
    limit_bps: AtomicU64,
    next_slot: Mutex<Instant>,
}

impl SpeedLimiter {
    fn new(limit_bps: Option<u64>) -> Self {
        Self {
            limit_bps: AtomicU64::new(limit_bps.unwrap_or(0)),
            next_slot: Mutex::new(Instant::now()),
        }
    }

    fn set_limit(&self, limit_bps: Option<u64>) {
        self.limit_bps
            .store(limit_bps.unwrap_or(0), Ordering::Relaxed);
    }

    async fn throttle(&self, bytes: usize) {
        let limit = self.limit_bps.load(Ordering::Relaxed);
        if limit == 0 || bytes == 0 {
            return;
        }

        let delay = Duration::from_secs_f64(bytes as f64 / limit as f64);
        let sleep_until = {
            let mut next = self.next_slot.lock().await;
            let now = Instant::now();
            let base = if *next > now { *next } else { now };
            let target = base + delay;
            *next = target;
            target
        };

        tokio::time::sleep_until(sleep_until.into()).await;
    }
}

pub struct DownloadManager {
    client: Client,
    event_tx: broadcast::Sender<DownloadEvent>,
    cancel_senders: Arc<Mutex<HashMap<Uuid, watch::Sender<bool>>>>,
    queue_semaphore: Arc<Semaphore>,
    speed_limiter: Arc<SpeedLimiter>,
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
        Self {
            client: Client::new(),
            event_tx,
            cancel_senders: Arc::new(Mutex::new(HashMap::new())),
            queue_semaphore: Arc::new(Semaphore::new(permits)),
            speed_limiter: Arc::new(SpeedLimiter::new(config.speed_limit_bps)),
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<DownloadEvent> {
        self.event_tx.subscribe()
    }

    pub fn set_speed_limit(&self, limit_bps: Option<u64>) {
        self.speed_limiter.set_limit(limit_bps);
    }

    /// Memulai atau melanjutkan unduhan di background task Tokio dengan antrean semaphore.
    pub async fn start(&self, mut task: DownloadTask) -> Result<(), DownloadError> {
        let (cancel_tx, cancel_rx) = watch::channel(false);
        self.cancel_senders.lock().await.insert(task.id, cancel_tx);

        let client = self.client.clone();
        let event_tx = self.event_tx.clone();
        let cancel_senders = Arc::clone(&self.cancel_senders);
        let semaphore = Arc::clone(&self.queue_semaphore);
        let limiter = Arc::clone(&self.speed_limiter);

        tokio::spawn(async move {
            let id = task.id;
            let _permit = match semaphore.acquire_owned().await {
                Ok(p) => p,
                Err(_) => return,
            };

            let result = run_task(&client, &mut task, &event_tx, cancel_rx, &limiter).await;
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
}

async fn run_task(
    client: &Client,
    task: &mut DownloadTask,
    event_tx: &broadcast::Sender<DownloadEvent>,
    cancel_rx: watch::Receiver<bool>,
    limiter: &Arc<SpeedLimiter>,
) -> Result<(), DownloadError> {
    if *cancel_rx.borrow() {
        return Err(DownloadError::Paused);
    }

    task.status = DownloadStatus::Probing;
    let probe = probe_url(client, &task.url).await?;

    if *cancel_rx.borrow() {
        return Err(DownloadError::Paused);
    }

    if task.filename.is_empty() {
        task.filename = probe.filename;
    }
    task.total_bytes = probe.total_bytes;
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

    let part_path = task.part_path();

    let total_known = probe.total_bytes;
    let use_multipart = matches!(
        (probe.total_bytes, probe.supports_range, task.connections),
        (Some(total), true, conns) if conns > 1 && total >= MULTIPART_THRESHOLD_BYTES
    );

    let mut seg_counters: Vec<Arc<AtomicU64>> = Vec::new();
    if use_multipart {
        let total = total_known.unwrap_or(0);
        if task.segments.is_empty() {
            task.segments = build_segments(total, task.connections);
        }
        // Validasi .cdmpart sebelum resume: kalau hilang/terpotong, jangan
        // biarkan set_len(total) membuat file sparse berisi nol yang terlihat selesai.
        let part_ok = matches!(fs::metadata(&part_path).await, Ok(meta) if meta.len() == total);
        if !part_ok {
            for seg in &mut task.segments {
                seg.downloaded = 0;
            }
            task.downloaded_bytes = 0;
        }
        seg_counters = task
            .segments
            .iter()
            .map(|s| Arc::new(AtomicU64::new(s.downloaded)))
            .collect();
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

    let download_result = if use_multipart {
        download_multipart(
            client,
            &probe.final_url,
            &part_path,
            total_known.unwrap_or(0),
            &mut task.segments,
            &seg_counters,
            &downloaded_counter,
            &cancel_rx,
            limiter,
        )
        .await
    } else {
        download_single(
            client,
            &probe.final_url,
            &part_path,
            task.downloaded_bytes,
            &downloaded_counter,
            &cancel_rx,
            limiter,
        )
        .await
    };

    progress_handle.abort();
    task.downloaded_bytes = downloaded_counter.load(Ordering::Relaxed);
    download_result?;

    fs::rename(&part_path, &task.destination).await?;
    task.status = DownloadStatus::Completed;
    Ok(())
}

async fn download_multipart(
    client: &Client,
    url: &str,
    part_path: &Path,
    total_bytes: u64,
    segments: &mut [Segment],
    seg_counters: &[Arc<AtomicU64>],
    counter: &Arc<AtomicU64>,
    cancel_rx: &watch::Receiver<bool>,
    limiter: &Arc<SpeedLimiter>,
) -> Result<(), DownloadError> {
    let file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(part_path)
        .await?;
    file.set_len(total_bytes).await?;
    drop(file);

    let mut join_set = JoinSet::new();
    for (idx, seg) in segments.iter().enumerate() {
        if seg.is_complete() {
            continue;
        }
        let client = client.clone();
        let url = url.to_string();
        let path = part_path.to_path_buf();
        let seg_clone = seg.clone();
        let seg_counter = Arc::clone(&seg_counters[idx]);
        let total_counter = Arc::clone(counter);
        let mut cancel_rx = cancel_rx.clone();
        let limiter = Arc::clone(limiter);

        join_set.spawn(async move {
            let mut attempt: u32 = 0;
            loop {
                let attempt_seg = Segment {
                    index: seg_clone.index,
                    start: seg_clone.start,
                    end: seg_clone.end,
                    downloaded: seg_counter.load(Ordering::Relaxed),
                };
                let res = download_segment(
                    &client,
                    &url,
                    &path,
                    attempt_seg,
                    &seg_counter,
                    &total_counter,
                    &mut cancel_rx,
                    &limiter,
                )
                .await;

                match res {
                    Ok(()) => return Ok(()),
                    Err(err) if is_retryable(&err) && attempt < MAX_SEGMENT_RETRIES => {
                        attempt += 1;
                        let delay = RETRY_BASE_DELAY * attempt;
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

async fn download_segment(
    client: &Client,
    url: &str,
    part_path: &Path,
    segment: Segment,
    seg_counter: &AtomicU64,
    total_counter: &AtomicU64,
    cancel_rx: &mut watch::Receiver<bool>,
    limiter: &SpeedLimiter,
) -> Result<(), DownloadError> {
    let start = segment.remaining_start();
    let range_header = format!("bytes={start}-{}", segment.end);

    let mut resp = client.get(url).header(RANGE, range_header).send().await?;
    let status = resp.status();
    // Wajib 206: server yang mengabaikan Range (200) akan menulis seluruh body
    // di offset segmen dan merusak file.
    if status != StatusCode::PARTIAL_CONTENT {
        return Err(DownloadError::UnexpectedStatus(status));
    }

    let mut file = OpenOptions::new().write(true).open(part_path).await?;
    file.seek(SeekFrom::Start(start)).await?;

    loop {
        if *cancel_rx.borrow() {
            file.flush().await?;
            return Err(DownloadError::Paused);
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
                    Some(bytes) => {
                        limiter.throttle(bytes.len()).await;
                        file.write_all(&bytes).await?;
                        let len = bytes.len() as u64;
                        seg_counter.fetch_add(len, Ordering::Relaxed);
                        total_counter.fetch_add(len, Ordering::Relaxed);
                    }
                    None => break,
                }
            }
        }
    }

    file.flush().await?;
    Ok(())
}

async fn download_single(
    client: &Client,
    url: &str,
    part_path: &Path,
    already: u64,
    counter: &Arc<AtomicU64>,
    cancel_rx: &watch::Receiver<bool>,
    limiter: &Arc<SpeedLimiter>,
) -> Result<(), DownloadError> {
    let mut req = client.get(url);
    // Resume single-stream: minta sisa byte dari offset terakhir.
    if already > 0 {
        req = req.header(RANGE, format!("bytes={already}-"));
    }
    let mut resp = req.send().await?;
    let status = resp.status();

    let resume_ok = already > 0 && status == StatusCode::PARTIAL_CONTENT;
    if already > 0 && !resume_ok {
        // Server mengabaikan Range: mulai ulang dari nol agar tidak append duplikat.
        counter.store(0, Ordering::Relaxed);
    }
    if !status.is_success() {
        return Err(DownloadError::UnexpectedStatus(status));
    }

    let mut file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(!resume_ok)
        .open(part_path)
        .await?;
    if resume_ok {
        file.seek(SeekFrom::Start(already)).await?;
    }

    let mut cancel_rx = cancel_rx.clone();
    loop {
        if *cancel_rx.borrow() {
            file.flush().await?;
            return Err(DownloadError::Paused);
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
                    Some(bytes) => {
                        limiter.throttle(bytes.len()).await;
                        file.write_all(&bytes).await?;
                        counter.fetch_add(bytes.len() as u64, Ordering::Relaxed);
                    }
                    None => break,
                }
            }
        }
    }

    file.flush().await?;
    Ok(())
}

/// Error yang layak di-retry: jaringan, timeout, dan status 5xx/429.
/// `Paused` dan 4xx lain tidak di-retry.
fn is_retryable(err: &DownloadError) -> bool {
    match err {
        DownloadError::Http(e) => {
            e.is_timeout() || e.is_connect() || e.is_request() || e.is_body() || e.is_decode()
        }
        DownloadError::Io(e) => matches!(
            e.kind(),
            std::io::ErrorKind::Interrupted | std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
        ),
        DownloadError::UnexpectedStatus(status) => {
            status.is_server_error() || status.as_u16() == 429
        }
        DownloadError::Paused | DownloadError::TaskNotFound(_) => false,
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
