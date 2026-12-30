//! Unduhan HLS VOD sederhana: playlist `.m3u8` (master atau media) diunduh
//! menjadi satu file `.ts` (MPEG-TS) atau `.mp4` (fMP4 dengan `EXT-X-MAP`).
//! Stream terenkripsi dan live belum didukung.

use crate::error::DownloadError;
use crate::model::{DownloadEvent, DownloadStatus, DownloadTask};
use reqwest::Url;
use std::time::{Duration, Instant};
use tokio::fs::{self, OpenOptions};
use tokio::io::AsyncWriteExt;
use tokio::sync::watch;

pub fn is_hls_url(url: &str) -> bool {
    Url::parse(url)
        .ok()
        .map(|u| u.path().to_ascii_lowercase().ends_with(".m3u8"))
        .unwrap_or(false)
}

fn attr_url(line: &str, name: &str) -> Option<String> {
    let key = format!("{name}=");
    let idx = line.find(&key)?;
    let rest = &line[idx + key.len()..];
    if let Some(stripped) = rest.strip_prefix('"') {
        stripped.split('"').next().map(str::to_string)
    } else {
        rest.split(',').next().map(|s| s.trim().to_string())
    }
}

fn parse_master(text: &str, base: &Url) -> Option<Url> {
    let mut best: Option<(u64, Url)> = None;
    let mut expect = false;
    let mut bandwidth = 0u64;
    for line in text.lines().map(str::trim) {
        if line.starts_with("#EXT-X-STREAM-INF") {
            bandwidth = line
                .split("BANDWIDTH=")
                .nth(1)
                .and_then(|s| s.split(|c: char| c == ',' || c == ' ').next())
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            expect = true;
        } else if expect && !line.is_empty() && !line.starts_with('#') {
            if let Ok(u) = base.join(line) {
                if best.as_ref().map(|(b, _)| bandwidth >= *b).unwrap_or(true) {
                    best = Some((bandwidth, u));
                }
            }
            expect = false;
        }
    }
    best.map(|(_, u)| u)
}

struct MediaPlaylist {
    map: Option<Url>,
    segments: Vec<Url>,
    live: bool,
    encrypted: bool,
}

fn parse_media(text: &str, base: &Url) -> MediaPlaylist {
    let mut map = None;
    let mut segments = Vec::new();
    let mut endlist = false;
    let mut encrypted = false;
    for line in text.lines().map(str::trim) {
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXT-X-MAP:") {
            if let Some(uri) = attr_url(rest, "URI") {
                if let Ok(u) = base.join(&uri) {
                    map = Some(u);
                }
            }
        } else if let Some(rest) = line.strip_prefix("#EXT-X-KEY:") {
            if rest.contains("AES-128") || rest.contains("SAMPLE-AES") {
                encrypted = true;
            }
        } else if line.starts_with("#EXT-X-ENDLIST") {
            endlist = true;
        } else if !line.starts_with('#') {
            if let Ok(u) = base.join(line) {
                segments.push(u);
            }
        }
    }
    let live = !segments.is_empty() && !endlist;
    MediaPlaylist {
        map,
        segments,
        live,
        encrypted,
    }
}

async fn fetch_text(client: &reqwest::Client, url: &Url) -> Result<String, DownloadError> {
    let mut last: Option<DownloadError> = None;
    for attempt in 0..3u32 {
        match client.get(url.clone()).send().await {
            Ok(resp) if resp.status().is_success() => match resp.text().await {
                Ok(t) => return Ok(t),
                Err(e) => last = Some(e.into()),
            },
            Ok(resp) => last = Some(DownloadError::UnexpectedStatus(resp.status())),
            Err(e) => last = Some(e.into()),
        }
        tokio::time::sleep(Duration::from_millis(400 * u64::from(attempt + 1))).await;
    }
    Err(last.unwrap_or_else(|| DownloadError::ShortBody("gagal mengambil playlist HLS".into())))
}

async fn fetch_segment_to_tmp(
    client: &reqwest::Client,
    url: &Url,
    tmp_path: &std::path::Path,
    cancel_rx: &watch::Receiver<bool>,
) -> Result<u64, DownloadError> {
    if *cancel_rx.borrow() {
        return Err(DownloadError::Paused);
    }
    let mut resp = client.get(url.clone()).send().await?;
    if !resp.status().is_success() {
        return Err(DownloadError::UnexpectedStatus(resp.status()));
    }
    let mut file = fs::File::create(tmp_path).await?;
    let mut written = 0u64;
    loop {
        if *cancel_rx.borrow() {
            return Err(DownloadError::Paused);
        }
        match resp.chunk().await? {
            Some(chunk) => {
                file.write_all(&chunk).await?;
                written += chunk.len() as u64;
            }
            None => break,
        }
    }
    file.flush().await?;
    Ok(written)
}

/// Unduh playlist HLS (VOD) dan gabungkan semua segmen menjadi satu file.
pub async fn download_hls(
    task: &mut DownloadTask,
    event_tx: &tokio::sync::broadcast::Sender<DownloadEvent>,
    cancel_rx: watch::Receiver<bool>,
) -> Result<(), DownloadError> {
    if *cancel_rx.borrow() {
        return Err(DownloadError::Paused);
    }
    let base = Url::parse(task.url.trim()).map_err(|e| {
        DownloadError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("URL HLS tidak valid: {e}"),
        ))
    })?;
    let ua = task
        .user_agent
        .clone()
        .unwrap_or_else(|| format!("CDM/{}", env!("CARGO_PKG_VERSION")));
    let client = crate::engine::build_task_client(&ua, task.referrer.as_deref());

    let first_text = fetch_text(&client, &base).await?;
    let (text, playlist_url) = if first_text.contains("#EXT-X-STREAM-INF") {
        let variant = parse_master(&first_text, &base)
            .ok_or_else(|| DownloadError::Unsupported("playlist HLS tanpa variant".into()))?;
        let t = fetch_text(&client, &variant).await?;
        (t, variant)
    } else {
        (first_text, base)
    };
    let media = parse_media(&text, &playlist_url);
    if media.encrypted {
        return Err(DownloadError::Unsupported(
            "HLS terenkripsi (AES-128/SAMPLE-AES)".into(),
        ));
    }
    if media.live {
        return Err(DownloadError::Unsupported("HLS live stream".into()));
    }
    if media.segments.is_empty() {
        return Err(DownloadError::ShortBody("playlist HLS kosong".into()));
    }

    let lower = task.filename.to_ascii_lowercase();
    let ext = if lower.is_empty() || lower.ends_with(".m3u8") {
        Some(if media.map.is_some() { "mp4" } else { "ts" })
    } else {
        None
    };
    download_plan(
        task,
        &client,
        media.map.as_ref(),
        &media.segments,
        ext,
        event_tx,
        cancel_rx,
    )
    .await
}

/// Unduh init (opsional) lalu semua segmen secara berurutan ke `task.destination`.
pub(crate) async fn download_plan(
    task: &mut DownloadTask,
    client: &reqwest::Client,
    init: Option<&Url>,
    segments: &[Url],
    output_ext: Option<&str>,
    event_tx: &tokio::sync::broadcast::Sender<DownloadEvent>,
    cancel_rx: watch::Receiver<bool>,
) -> Result<(), DownloadError> {
    if *cancel_rx.borrow() {
        return Err(DownloadError::Paused);
    }
    if segments.is_empty() {
        return Err(DownloadError::ShortBody("playlist kosong".into()));
    }
    if let Some(ext) = output_ext {
        let stem = if task.filename.is_empty() {
            "video"
        } else {
            match task.filename.rfind('.') {
                Some(dot) => &task.filename[..dot],
                None => task.filename.as_str(),
            }
        };
        let base_name = if stem.is_empty() { "video" } else { stem };
        task.filename = format!("{base_name}.{ext}");
        let dir = task
            .destination
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_default();
        task.destination = dir.join(&task.filename);
    }
    if let Some(parent) = task.destination.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).await?;
        }
    }

    let part_path = task.part_path();
    let part_exists = matches!(fs::metadata(&part_path).await, Ok(m) if m.len() > 0);
    if !part_exists || task.hls_segments_done > segments.len() {
        task.hls_segments_done = 0;
        task.downloaded_bytes = 0;
        let _ = fs::remove_file(&part_path).await;
    }
    let tmp_path = part_path.with_extension("hlsseg.tmp");
    let _ = fs::remove_file(&tmp_path).await;

    task.status = DownloadStatus::Downloading;
    let _ = event_tx.send(DownloadEvent::Started {
        id: task.id,
        filename: task.filename.clone(),
        total_bytes: None,
    });

    let mut written = if task.hls_segments_done > 0 {
        fs::metadata(&part_path).await.map(|m| m.len()).unwrap_or(0)
    } else {
        0
    };
    task.downloaded_bytes = written;

    if let Some(init_url) = init {
        if task.hls_segments_done == 0 && written == 0 {
            let resp = client.get(init_url.clone()).send().await?;
            if !resp.status().is_success() {
                return Err(DownloadError::UnexpectedStatus(resp.status()));
            }
            let bytes = resp.bytes().await?;
            let mut f = OpenOptions::new()
                .create(true)
                .append(true)
                .open(&part_path)
                .await?;
            f.write_all(&bytes).await?;
            f.flush().await?;
            written += bytes.len() as u64;
        }
    }

    let mut last_emit = Instant::now();
    let mut last_bytes = written;
    for idx in task.hls_segments_done..segments.len() {
        if *cancel_rx.borrow() {
            task.downloaded_bytes = written;
            task.total_bytes = Some(written);
            return Err(DownloadError::Paused);
        }
        let seg_url = segments[idx].clone();
        let mut attempt = 0u32;
        loop {
            match fetch_segment_to_tmp(client, &seg_url, &tmp_path, &cancel_rx).await {
                Ok(len) => {
                    let data = fs::read(&tmp_path).await?;
                    let mut f = OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(&part_path)
                        .await?;
                    f.write_all(&data).await?;
                    f.flush().await?;
                    let _ = fs::remove_file(&tmp_path).await;
                    written += len;
                    task.hls_segments_done = idx + 1;
                    task.downloaded_bytes = written;
                    let now = Instant::now();
                    if now.duration_since(last_emit) >= Duration::from_millis(400) {
                        let elapsed = now.duration_since(last_emit).as_secs_f64().max(0.001);
                        let speed = ((written.saturating_sub(last_bytes)) as f64 / elapsed) as u64;
                        last_emit = now;
                        last_bytes = written;
                        let _ = event_tx.send(DownloadEvent::Progress {
                            id: task.id,
                            downloaded_bytes: written,
                            total_bytes: None,
                            speed_bps: speed,
                        });
                        let _ = event_tx.send(DownloadEvent::Checkpoint {
                            id: task.id,
                            downloaded_bytes: written,
                            segments: Vec::new(),
                        });
                    }
                    break;
                }
                Err(DownloadError::Paused) => {
                    task.downloaded_bytes = written;
                    task.total_bytes = Some(written);
                    return Err(DownloadError::Paused);
                }
                Err(_) if attempt < 3 => {
                    attempt += 1;
                    tokio::time::sleep(Duration::from_millis(500 * u64::from(attempt))).await;
                    if *cancel_rx.borrow() {
                        task.downloaded_bytes = written;
                        task.total_bytes = Some(written);
                        return Err(DownloadError::Paused);
                    }
                }
                Err(err) => return Err(err),
            }
        }
    }

    task.total_bytes = Some(written);
    task.downloaded_bytes = written;
    let _ = event_tx.send(DownloadEvent::Progress {
        id: task.id,
        downloaded_bytes: written,
        total_bytes: Some(written),
        speed_bps: 0,
    });
    let _ = event_tx.send(DownloadEvent::Checkpoint {
        id: task.id,
        downloaded_bytes: written,
        segments: Vec::new(),
    });
    fs::rename(&part_path, &task.destination).await?;
    task.status = DownloadStatus::Completed;
    Ok(())
}
