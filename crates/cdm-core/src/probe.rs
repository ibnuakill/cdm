use crate::error::DownloadError;
use crate::model::ProbeResult;
use reqwest::header::{CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_RANGE, RANGE};
use reqwest::{Client, StatusCode};

/// Melakukan probe URL untuk mengetahui ukuran file, nama file, dan dukungan HTTP Range.
pub async fn probe_url(client: &Client, url: &str) -> Result<ProbeResult, DownloadError> {
    // HEAD hanya jalur cepat untuk metadata; `Accept-Ranges` tidak dipercaya sendirian.
    let mut head_meta: Option<(String, Option<u64>, String)> = None;
    if let Ok(resp) = client.head(url).send().await {
        if resp.status().is_success() {
            let final_url = resp.url().to_string();
            let headers = resp.headers();
            let total_bytes = headers
                .get(CONTENT_LENGTH)
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.parse::<u64>().ok());
            let filename = extract_filename(headers.get(CONTENT_DISPOSITION), &final_url);
            head_meta = Some((final_url, total_bytes, filename));
        }
    }

    // Bukti nyata dukungan Range: GET bytes=0-0 harus membalas 206.
    let resp = client.get(url).header(RANGE, "bytes=0-0").send().await?;
    let status = resp.status();
    if status == StatusCode::RANGE_NOT_SATISFIABLE {
        // File kosong (atau total tidak diketahui): tidak bisa multipart.
        let final_url = resp.url().to_string();
        let (final_url, total_bytes, filename) = match head_meta {
            Some((fu, tb, fname)) => (fu, tb, fname),
            None => (final_url, Some(0), "download.bin".to_string()),
        };
        return Ok(ProbeResult {
            final_url,
            filename,
            total_bytes,
            supports_range: false,
        });
    }
    if !status.is_success() && status != StatusCode::PARTIAL_CONTENT {
        return Err(DownloadError::UnexpectedStatus(status));
    }

    let final_url = resp.url().to_string();
    let headers = resp.headers();
    let supports_range = status == StatusCode::PARTIAL_CONTENT;
    let total_bytes = headers
        .get(CONTENT_RANGE)
        .and_then(|v| v.to_str().ok())
        .and_then(parse_total_from_content_range)
        .or_else(|| {
            headers
                .get(CONTENT_LENGTH)
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.parse::<u64>().ok())
        })
        .or_else(|| head_meta.as_ref().and_then(|m| m.1));
    let filename = extract_filename(headers.get(CONTENT_DISPOSITION), &final_url);

    Ok(ProbeResult {
        final_url,
        filename,
        total_bytes,
        supports_range,
    })
}

fn parse_total_from_content_range(value: &str) -> Option<u64> {
    let (_, total) = value.split_once('/')?;
    if total.trim() == "*" {
        return None;
    }
    total.trim().parse::<u64>().ok()
}

fn extract_filename(
    content_disposition: Option<&reqwest::header::HeaderValue>,
    url: &str,
) -> String {
    if let Some(cd) = content_disposition.and_then(|v| v.to_str().ok()) {
        for part in cd.split(';') {
            let trimmed = part.trim();
            if let Some(rest) = trimmed.strip_prefix("filename=") {
                let cleaned = rest.trim_matches('"').trim();
                if !cleaned.is_empty() {
                    return sanitize_filename(cleaned);
                }
            }
        }
    }

    url.split('?')
        .next()
        .and_then(|base| base.rsplit('/').next())
        .filter(|name| !name.is_empty())
        .map(sanitize_filename)
        .unwrap_or_else(|| "download.bin".to_string())
}

/// Buang komponen path dari nama file dari server (cegah path traversal).
fn sanitize_filename(name: &str) -> String {
    let base = name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(name)
        .trim()
        .trim_matches('"');
    let base = base.trim_matches('.');
    if base.is_empty() || base == "." || base == ".." {
        "download.bin".to_string()
    } else {
        base.to_string()
    }
}
