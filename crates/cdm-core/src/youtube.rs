//! Resolver link YouTube -> URL media langsung (googlevideo).
//!
//! Pakai klien InnerTube `ANDROID_VR` (satu-satunya klien yang saat ini
//! mengembalikan format tanpa signature cipher). Yang diambil hanya format
//! muxed (video+audio) supaya hasil unduhan langsung bisa diputar tanpa ffmpeg.

use crate::error::DownloadError;
use serde_json::Value;

const CLIENT_NAME: &str = "ANDROID_VR";
const CLIENT_VERSION: &str = "1.60.19";
const CLIENT_UA: &str =
    "com.google.android.apps.youtube.vr.oculus/1.60.19 (Linux; U; Android 12; en_US) gzip";

#[derive(Debug, Clone)]
pub struct ResolvedVideo {
    pub url: String,
    pub filename: String,
    pub title: String,
}

/// Apakah URL ini halaman/tautan YouTube.
pub fn is_youtube_url(url: &str) -> bool {
    video_id(url).is_some()
}

/// Ambil ID video dari berbagai bentuk URL YouTube.
pub fn video_id(url: &str) -> Option<String> {
    let trimmed = url.trim();
    let rest = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .or_else(|| trimmed.strip_prefix("//"))
        .unwrap_or(trimmed);
    let (host, path) = match rest.split_once('/') {
        Some((h, p)) => (h.to_ascii_lowercase(), p),
        None => return None,
    };
    let host = host.trim_start_matches("www.").trim_start_matches("m.");
    let is_yt = host == "youtu.be" || host.ends_with(".youtube.com") || host == "youtube.com";
    if !is_yt {
        return None;
    }

    if host == "youtu.be" {
        let id = path.split(['?', '#', '/']).next()?;
        return valid_id(id);
    }

    let (path_only, query) = match path.split_once('?') {
        Some((p, q)) => (p, q),
        None => (path, ""),
    };
    if let Some(rest) = path_only.strip_prefix("watch") {
        let _ = rest;
        if let Some(id) = query_param(query, "v") {
            return valid_id(&id);
        }
    }
    for prefix in ["shorts/", "embed/", "live/", "v/"] {
        if let Some(rest) = path_only.strip_prefix(prefix) {
            let id = rest.split(['/', '?', '#']).next().unwrap_or("");
            return valid_id(id);
        }
    }
    None
}

fn valid_id(id: &str) -> Option<String> {
    let ok = id.len() == 11 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    ok.then(|| id.to_string())
}

fn query_param(query: &str, key: &str) -> Option<String> {
    query.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=')?;
        (k == key).then(|| v.to_string())
    })
}

/// Resolve URL YouTube menjadi tautan media langsung + nama file.
/// `preferred_itag` memilih format muxed tertentu; kalau tidak ada, ambil bitrate tertinggi.
pub async fn resolve(
    client: &reqwest::Client,
    url: &str,
    preferred_itag: Option<u32>,
) -> Result<ResolvedVideo, DownloadError> {
    let id = video_id(url).ok_or_else(|| DownloadError::Youtube("Bukan URL YouTube".into()))?;
    let body = serde_json::json!({
        "context": { "client": {
            "clientName": CLIENT_NAME,
            "clientVersion": CLIENT_VERSION,
            "hl": "id",
            "gl": "ID",
        }},
        "videoId": id,
        "contentCheckOk": true,
        "racyCheckOk": true,
    });
    let resp = client
        .post("https://www.youtube.com/youtubei/v1/player?prettyPrint=false")
        .header(reqwest::header::USER_AGENT, CLIENT_UA)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(body.to_string())
        .send()
        .await?;
    if !resp.status().is_success() {
        return Err(DownloadError::Youtube(format!(
            "YouTube membalas status {}",
            resp.status()
        )));
    }
    let data: Value = serde_json::from_str(&resp.text().await?)
        .map_err(|e| DownloadError::Youtube(format!("Respons YouTube tidak valid: {e}")))?;
    let status = data
        .pointer("/playabilityStatus/status")
        .and_then(Value::as_str)
        .unwrap_or("");
    if status != "OK" {
        let reason = data
            .pointer("/playabilityStatus/reason")
            .and_then(Value::as_str)
            .unwrap_or("Video tidak bisa diputar");
        return Err(DownloadError::Youtube(reason.to_string()));
    }

    let formats = data
        .pointer("/streamingData/formats")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    // Format muxed (video+audio) ada di `formats`; pilih kualitas tertinggi.
    let mut best: Option<(u64, String)> = None;
    let mut wanted: Option<String> = None;
    for f in &formats {
        let Some(link) = f.get("url").and_then(Value::as_str) else { continue };
        let mime = f.get("mimeType").and_then(Value::as_str).unwrap_or("");
        if !mime.starts_with("video/") && !mime.starts_with("audio/") {
            continue;
        }
        let itag = f.get("itag").and_then(Value::as_u64).unwrap_or(0);
        if preferred_itag.map(|p| p as u64 == itag).unwrap_or(false) {
            wanted = Some(link.to_string());
        }
        let bitrate = f.get("bitrate").and_then(Value::as_u64).unwrap_or(0);
        if best.as_ref().map(|(b, _)| bitrate > *b).unwrap_or(true) {
            best = Some((bitrate, link.to_string()));
        }
    }
    let direct = match wanted.or_else(|| best.map(|(_, link)| link)) {
        Some(link) => link,
        None => {
            return Err(DownloadError::Youtube("Tidak ada format muxed untuk video ini".into()));
        }
    };

    let title = data
        .pointer("/videoDetails/title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .unwrap_or("youtube-video")
        .to_string();
    let filename = format!("{}.mp4", sanitize_file_name(&title));

    Ok(ResolvedVideo {
        url: direct,
        filename,
        title,
    })
}

fn sanitize_file_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    let cleaned = cleaned.trim().trim_end_matches('.').trim();
    if cleaned.is_empty() {
        "youtube-video".to_string()
    } else {
        cleaned.chars().take(150).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_video_ids() {
        for url in [
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
            "https://youtu.be/dQw4w9WgXcQ",
            "https://www.youtube.com/shorts/dQw4w9WgXcQ",
            "https://m.youtube.com/watch?app=desktop&v=dQw4w9WgXcQ",
            "https://www.youtube.com/embed/dQw4w9WgXcQ",
        ] {
            assert_eq!(video_id(url).as_deref(), Some("dQw4w9WgXcQ"), "{url}");
        }
        assert!(video_id("https://example.com/watch?v=dQw4w9WgXcQ").is_none());
        assert!(video_id("https://example.com/file.zip").is_none());
    }

    #[tokio::test]
    #[ignore = "butuh jaringan"]
    async fn resolves_real_video() {
        let client = reqwest::Client::new();
        let v = resolve(&client, "https://www.youtube.com/watch?v=dQw4w9WgXcQ", None)
            .await
            .expect("resolve");
        println!("file={} title={}", v.filename, v.title);
        assert!(v.url.starts_with("https://"));
        assert!(v.filename.ends_with(".mp4"));
    }
}
