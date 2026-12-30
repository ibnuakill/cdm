use crate::error::DownloadError;
use crate::model::ProbeResult;
use reqwest::header::{
    HeaderMap, HeaderValue, CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_RANGE, ETAG, LAST_MODIFIED,
    RANGE, REFERER, USER_AGENT,
};
use reqwest::{Client, RequestBuilder, StatusCode};

/// UA browser fallback untuk server yang menolak UA `CDM/x.y.z`.
pub const BROWSER_FALLBACK_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

fn cdm_user_agent() -> String {
    concat!("CDM/", env!("CARGO_PKG_VERSION")).to_string()
}

fn is_ua_rejection(status: StatusCode) -> bool {
    matches!(status.as_u16(), 400 | 401 | 403 | 404 | 406 | 451)
}

/// Urutan UA yang dicoba: UA dari task/ekstensi bila ada, lalu UA CDM, lalu
/// fallback UA browser. Dedupe tanpa peduli huruf besar/kecil.
fn candidate_user_agents(preferred: Option<&str>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if let Some(p) = preferred.map(str::trim).filter(|s| !s.is_empty()) {
        out.push(p.to_string());
    }
    for ua in [cdm_user_agent(), BROWSER_FALLBACK_UA.to_string()] {
        if !out.iter().any(|s| s.eq_ignore_ascii_case(&ua)) {
            out.push(ua);
        }
    }
    out
}

fn apply_headers(mut req: RequestBuilder, ua: &str, referrer: Option<&str>) -> RequestBuilder {
    req = req.header(USER_AGENT, ua);
    if let Some(r) = referrer.map(str::trim).filter(|s| !s.is_empty()) {
        if let Ok(v) = HeaderValue::from_str(r) {
            req = req.header(REFERER, v);
        }
    }
    req
}

/// Melakukan probe URL untuk mengetahui ukuran file, nama file, dukungan HTTP Range,
/// serta validator (ETag / Last-Modified) yang dipakai untuk resume aman.
///
/// Cukup satu permintaan ranged GET `bytes=0-0` untuk mendapatkan metadata; HEAD
/// hanya dipakai sebagai fallback bila server membalas 416 (file kosong).
///
/// `user_agent` adalah UA dari task (dikirim ekstensi). Server yang menolak UA
/// (400/401/403/404/406/451) dicoba ulang dengan UA CDM lalu fallback UA browser;
/// `ProbeResult.user_agent` berisi UA yang berhasil dipakai.
pub async fn probe_url(
    client: &Client,
    url: &str,
    user_agent: Option<&str>,
    referrer: Option<&str>,
) -> Result<ProbeResult, DownloadError> {
    let mut last_err: Option<DownloadError> = None;
    for ua in candidate_user_agents(user_agent) {
        match probe_once(client, url, &ua, referrer).await {
            Ok(mut res) => {
                res.user_agent = ua;
                return Ok(res);
            }
            Err(err) => {
                let retry = matches!(&err, DownloadError::UnexpectedStatus(s) if is_ua_rejection(*s));
                if retry {
                    last_err = Some(err);
                    continue;
                }
                return Err(err);
            }
        }
    }
    Err(last_err.unwrap_or(DownloadError::UnexpectedStatus(StatusCode::FORBIDDEN)))
}

async fn probe_once(
    client: &Client,
    url: &str,
    ua: &str,
    referrer: Option<&str>,
) -> Result<ProbeResult, DownloadError> {
    let resp = apply_headers(client.get(url), ua, referrer)
        .header(RANGE, "bytes=0-0")
        .send()
        .await?;
    let status = resp.status();
    let final_url = resp.url().to_string();
    let headers = resp.headers().clone();
    drop(resp);

    let (supports_range, total_bytes): (bool, Option<u64>) = match status {
        StatusCode::PARTIAL_CONTENT => (
            true,
            headers
                .get(CONTENT_RANGE)
                .and_then(|v| v.to_str().ok())
                .and_then(parse_total_from_content_range),
        ),
        StatusCode::OK => {
            // Server mengabaikan Range: ukuran dari Content-Length (bisa tidak ada).
            (false, content_length(&headers))
        }
        StatusCode::RANGE_NOT_SATISFIABLE => {
            // File kosong atau server menolak range: coba HEAD untuk metadata.
            if let Ok(head) = apply_headers(client.head(&final_url), ua, referrer).send().await {
                if head.status().is_success() {
                    let h = head.headers().clone();
                    let head_url = head.url().to_string();
                    return Ok(ProbeResult {
                        final_url: head_url.clone(),
                        filename: extract_filename(h.get(CONTENT_DISPOSITION), &head_url),
                        total_bytes: content_length(&h).or(Some(0)),
                        supports_range: false,
                        etag: header_string(&h, ETAG),
                        last_modified: header_string(&h, LAST_MODIFIED),
                        user_agent: String::new(),
                        server_checksum: parse_server_checksum(&h),
                    });
                }
            }
            (false, Some(0))
        }
        other if other.is_success() => (false, content_length(&headers)),
        other => return Err(DownloadError::UnexpectedStatus(other)),
    };

    let filename = extract_filename(headers.get(CONTENT_DISPOSITION), &final_url);
    Ok(ProbeResult {
        final_url,
        filename,
        total_bytes,
        supports_range,
        etag: header_string(&headers, ETAG),
        last_modified: header_string(&headers, LAST_MODIFIED),
        user_agent: String::new(),
        server_checksum: parse_server_checksum(&headers),
    })
}

/// Ambil checksum yang diiklankan server dari header standar:
/// `Repr-Digest`/`Digest` (`sha-256=:base64:`, `md5=base64`), `x-goog-hash`
/// (`sha256=base64,md5=base64`), dan `Content-MD5` (base64).
fn parse_server_checksum(headers: &HeaderMap) -> Option<String> {
    use base64::Engine as _;
    use crate::checksum::hex_lower;

    fn decode_b64(s: &str) -> Option<Vec<u8>> {
        let t = s.trim().trim_matches(':').trim();
        base64::engine::general_purpose::STANDARD.decode(t).ok()
    }

    // SHA-256 diutamakan daripada MD5.
    for name in ["repr-digest", "digest", "x-goog-hash"] {
        for value in headers.get_all(name) {
            let Ok(text) = value.to_str() else { continue };
            for part in text.split(',') {
                let Some((k, v)) = part.split_once('=') else { continue };
                let key = k.trim().to_ascii_lowercase();
                if key == "sha-256" || key == "sha256" {
                    if let Some(bytes) = decode_b64(v) {
                        if bytes.len() == 32 {
                            return Some(format!("sha256:{}", hex_lower(&bytes)));
                        }
                    }
                }
            }
        }
    }
    for name in ["digest", "x-goog-hash"] {
        for value in headers.get_all(name) {
            let Ok(text) = value.to_str() else { continue };
            for part in text.split(',') {
                let Some((k, v)) = part.split_once('=') else { continue };
                let key = k.trim().to_ascii_lowercase();
                if key == "md5" {
                    if let Some(bytes) = decode_b64(v) {
                        if bytes.len() == 16 {
                            return Some(format!("md5:{}", hex_lower(&bytes)));
                        }
                    }
                }
            }
        }
    }
    if let Some(v) = headers.get("content-md5").and_then(|v| v.to_str().ok()) {
        if let Some(bytes) = decode_b64(v) {
            if bytes.len() == 16 {
                return Some(format!("md5:{}", hex_lower(&bytes)));
            }
        }
    }
    None
}

fn header_string(headers: &HeaderMap, name: reqwest::header::HeaderName) -> Option<String> {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn content_length(headers: &HeaderMap) -> Option<u64> {
    headers
        .get(CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
}

fn parse_total_from_content_range(value: &str) -> Option<u64> {
    let (_, total) = value.split_once('/')?;
    if total.trim() == "*" {
        return None;
    }
    total.trim().parse::<u64>().ok()
}

/// Parse parameter Content-Disposition, menghormati tanda kutip dan mendukung `filename*`.
fn disposition_params(value: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut parts: Vec<String> = Vec::new();
    for ch in value.chars() {
        match ch {
            '"' => {
                in_quotes = !in_quotes;
                current.push(ch);
            }
            ';' if !in_quotes => {
                parts.push(std::mem::take(&mut current));
            }
            _ => current.push(ch),
        }
    }
    parts.push(current);
    for part in parts.into_iter().skip(1) {
        let Some((k, v)) = part.split_once('=') else {
            continue;
        };
        let key = k.trim().to_ascii_lowercase();
        let val = v.trim().trim_matches('"').trim().to_string();
        if !key.is_empty() && !val.is_empty() {
            out.push((key, val));
        }
    }
    out
}

/// Decode nilai RFC 8187 `charset'lang'percent-encoded`.
fn decode_rfc5987(value: &str) -> Option<String> {
    let mut it = value.splitn(3, '\'');
    let _charset = it.next()?;
    let _lang = it.next()?;
    let encoded = it.next()?;
    Some(percent_decode(encoded))
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = (bytes[i + 1] as char).to_digit(16);
            let lo = (bytes[i + 2] as char).to_digit(16);
            if let (Some(hi), Some(lo)) = (hi, lo) {
                out.push((hi * 16 + lo) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn extract_filename(content_disposition: Option<&HeaderValue>, url: &str) -> String {
    if let Some(cd) = content_disposition.and_then(|v| v.to_str().ok()) {
        let params = disposition_params(cd);
        // filename* (RFC 5987) lebih diutamakan daripada filename biasa.
        if let Some((_, value)) = params.iter().find(|(k, _)| k == "filename*") {
            if let Some(decoded) = decode_rfc5987(value) {
                let cleaned = sanitize_filename(&decoded);
                if !cleaned.is_empty() {
                    return cleaned;
                }
            }
        }
        if let Some((_, value)) = params.iter().find(|(k, _)| k == "filename") {
            let decoded = percent_decode(value);
            let cleaned = sanitize_filename(&decoded);
            if !cleaned.is_empty() {
                return cleaned;
            }
        }
    }

    let from_url = url
        .split('?')
        .next()
        .and_then(|base| base.rsplit('/').next())
        .filter(|name| !name.is_empty())
        .map(percent_decode)
        .map(|name| sanitize_filename(&name))
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "download.bin".to_string());
    from_url
}

/// Buang komponen path dan karakter terlarang dari nama file dari server
/// (cegah path traversal dan nama tidak valid di Windows).
fn sanitize_filename(name: &str) -> String {
    let base = name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(name)
        .trim()
        .trim_matches('"');
    let mut cleaned: String = base
        .chars()
        .filter(|c| !c.is_control())
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '|' | '?' | '*' => '_',
            _ => c,
        })
        .collect();
    cleaned = cleaned.trim().trim_end_matches(['.', ' ']).to_string();
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        return "download.bin".to_string();
    }
    // Nama perangkat reserved Windows (CON, NUL, COM1, ...), termasuk dengan ekstensi.
    let stem = cleaned.split('.').next().unwrap_or(&cleaned).trim().to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.len() == 4
            && stem.as_bytes()[3].is_ascii_digit());
    if reserved {
        cleaned = format!("_{cleaned}");
    }
    // Batasi panjang (aman di bawah 255 byte/karakter).
    if cleaned.chars().count() > 150 {
        let ext = std::path::Path::new(&cleaned)
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| format!(".{}", e.chars().take(16).collect::<String>()))
            .unwrap_or_default();
        let name_part: String = cleaned
            .chars()
            .take(150usize.saturating_sub(ext.chars().count()))
            .collect();
        cleaned = format!("{}{}", name_part.trim_end_matches(['.', ' ']), ext);
    }
    cleaned
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(v: &'static str) -> HeaderValue {
        HeaderValue::from_static(v)
    }

    #[test]
    fn parses_plain_filename() {
        let h = header("attachment; filename=\"report final.pdf\"");
        assert_eq!(extract_filename(Some(&h), "https://x/y"), "report final.pdf");
    }

    #[test]
    fn parses_quoted_semicolon() {
        let h = header("attachment; filename=\"a;b.zip\"");
        assert_eq!(extract_filename(Some(&h), "https://x/y"), "a;b.zip");
    }

    #[test]
    fn prefers_rfc5987_filename() {
        let h = header("attachment; filename=\"fallback.zip\"; filename*=UTF-8''na%C3%AFve%20report.zip");
        assert_eq!(extract_filename(Some(&h), "https://x/y"), "naïve report.zip");
    }

    #[test]
    fn strips_traversal_and_invalid_chars() {
        let h = header("attachment; filename=\"../../ev:il?.exe\"");
        assert_eq!(extract_filename(Some(&h), "https://x/y"), "ev_il_.exe");
    }

    #[test]
    fn prefixes_reserved_device_names() {
        let h = header("attachment; filename=\"CON.txt\"");
        assert_eq!(extract_filename(Some(&h), "https://x/y"), "_CON.txt");
    }

    #[test]
    fn falls_back_to_url_name() {
        assert_eq!(
            extract_filename(None, "https://example.com/files/my%20file.zip?token=1"),
            "my file.zip"
        );
        assert_eq!(extract_filename(None, "https://example.com/"), "download.bin");
    }

    #[test]
    fn parses_digest_headers() {
        use reqwest::header::HeaderMap;
        let mut h = HeaderMap::new();
        // md5("abc") = 900150983cd24fb0d6963f7d28e17f72 -> base64 kAFQmDzST7DWlj99KOF/cg==
        h.insert("x-goog-hash", "crc32c=n03x6A==,md5=kAFQmDzST7DWlj99KOF/cg==".parse().unwrap());
        assert_eq!(
            parse_server_checksum(&h).as_deref(),
            Some("md5:900150983cd24fb0d6963f7d28e17f72")
        );

        let mut h = HeaderMap::new();
        let sha_b64 = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";
        h.insert("repr-digest", format!("sha-256=:{sha_b64}:").parse().unwrap());
        assert_eq!(
            parse_server_checksum(&h).as_deref(),
            Some(format!("sha256:{}", "0".repeat(64)).as_str())
        );

        let mut h = HeaderMap::new();
        h.insert("content-md5", "kAFQmDzST7DWlj99KOF/cg==".parse().unwrap());
        assert_eq!(
            parse_server_checksum(&h).as_deref(),
            Some("md5:900150983cd24fb0d6963f7d28e17f72")
        );
    }

    #[test]
    fn ua_candidates_have_fallback_and_dedupe() {
        let c = candidate_user_agents(Some("CustomUA/1"));
        assert_eq!(c[0], "CustomUA/1");
        assert!(c.iter().any(|u| u.contains("CDM/")));
        assert!(c.iter().any(|u| u == BROWSER_FALLBACK_UA));
        let c = candidate_user_agents(Some(BROWSER_FALLBACK_UA));
        assert_eq!(c.iter().filter(|u| u.as_str() == BROWSER_FALLBACK_UA).count(), 1);
        assert_eq!(c.len(), 2);
    }

    #[tokio::test]
    async fn probe_retries_ua_and_sends_referer() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = vec![0u8; 4096];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase();
                let allowed = req.contains("mozilla/5.0")
                    && req.contains("referer: https://example.com/page");
                let resp = if allowed {
                    "HTTP/1.1 206 Partial Content
Content-Range: bytes 0-0/4
Content-Length: 1
Connection: close

x"
                } else {
                    "HTTP/1.1 404 Not Found
Content-Length: 0
Connection: close

"
                };
                let _ = sock.write_all(resp.as_bytes()).await;
                let _ = sock.shutdown().await;
            }
        });

        let client = Client::builder()
            .user_agent("CDM/test")
            .build()
            .unwrap();
        let url = format!("http://{addr}/file.bin");
        // UA dari ekstensi ditolak server => fallback UA browser + Referer lolos.
        let res = probe_url(
            &client,
            &url,
            Some("SomeExtensionUA/1"),
            Some("https://example.com/page"),
        )
        .await
        .unwrap();
        assert!(res.supports_range);
        assert_eq!(res.total_bytes, Some(4));
        assert!(res.user_agent.contains("Mozilla/5.0"));
        assert_eq!(res.filename, "file.bin");

        server.abort();
    }
}
