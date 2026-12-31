//! Konfigurasi proxy untuk semua jalur HTTP CDM (engine, HLS, DASH, YouTube, probe).
//!
//! Mode:
//! - `System`: ikut setelan proxy Windows (Settings → Network → Proxy), termasuk daftar
//!   bypass-nya. Variabel environment `HTTP_PROXY`/`HTTPS_PROXY` sengaja diabaikan, sama
//!   seperti browser: variabel sisa proxy yang sudah mati tidak boleh menggagalkan unduhan.
//! - `Direct`: koneksi langsung, tanpa proxy apa pun.
//! - `Manual`: satu URL proxy (mis. `http://127.0.0.1:8080`, `socks5://host:1080`) plus
//!   daftar bypass opsional.

use reqwest::ClientBuilder;
use std::sync::RwLock;

/// Mode proxy yang dipakai semua client HTTP CDM.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ProxyMode {
    /// Ikut setelan proxy sistem (default).
    #[default]
    System,
    /// Langsung ke server, tanpa proxy.
    Direct,
    /// Proxy manual: URL + daftar bypass dipisah koma/titik-koma.
    Manual { url: String, bypass: String },
}

static CURRENT: RwLock<ProxyMode> = RwLock::new(ProxyMode::System);

/// Ganti mode proxy global. Dipanggil dari engine dan dari dialog Options.
pub fn set(mode: ProxyMode) {
    if let Ok(mut g) = CURRENT.write() {
        *g = mode;
    }
}

/// Mode proxy yang sedang aktif.
pub fn current() -> ProxyMode {
    CURRENT.read().map(|g| g.clone()).unwrap_or_default()
}

/// Terapkan mode proxy aktif ke `builder` yang sedang disusun.
///
/// Selalu mematikan deteksi otomatis reqwest (env var / setelan sistem) supaya hanya
/// keputusan CDM yang dipakai.
pub fn apply(builder: ClientBuilder) -> ClientBuilder {
    apply_mode(builder, &current())
}

/// Terapkan `mode` tertentu (dipakai test dan engine).
pub fn apply_mode(builder: ClientBuilder, mode: &ProxyMode) -> ClientBuilder {
    match mode {
        ProxyMode::Direct => builder.no_proxy(),
        ProxyMode::System => match system_proxy_raw() {
            Some((server, bypass)) => with_proxy(builder, &server, &bypass),
            None => builder.no_proxy(),
        },
        ProxyMode::Manual { url, bypass } => {
            let url = normalize_proxy_url(url);
            if url.is_empty() {
                builder.no_proxy()
            } else {
                with_proxy(builder, &url, bypass)
            }
        }
    }
}

fn with_proxy(builder: ClientBuilder, server: &str, bypass: &str) -> ClientBuilder {
    let builder = builder.no_proxy();
    match proxy_for(server, bypass) {
        Some(p) => builder.proxy(p),
        None => builder,
    }
}

/// Susun `reqwest::Proxy` dari nilai `ProxyServer` gaya Windows (`host:port` atau
/// `http=host:port;https=host:port`) atau satu URL proxy, plus daftar bypass.
fn proxy_for(server: &str, bypass: &str) -> Option<reqwest::Proxy> {
    let bypass_list = bypass_to_no_proxy(bypass);
    let no_proxy = (!bypass_list.is_empty())
        .then(|| reqwest::NoProxy::from_string(&bypass_list))
        .flatten();

    if server.contains('=') {
        // Format per-skema Windows: "http=host:port;https=host:port;socks=host:port".
        let mut per: Vec<(String, String)> = Vec::new();
        for part in server.split(';') {
            let Some((scheme, addr)) = part.split_once('=') else {
                continue;
            };
            let addr = addr.trim();
            if addr.is_empty() {
                continue;
            }
            per.push((scheme.trim().to_ascii_lowercase(), normalize_proxy_url(addr)));
        }
        if per.is_empty() {
            return None;
        }
        let mut proxy = reqwest::Proxy::custom(move |url| {
            let scheme = url.scheme();
            per.iter()
                .find(|(s, _)| s == scheme)
                .map(|(_, addr)| addr.clone())
        });
        if let Some(np) = no_proxy {
            proxy = proxy.no_proxy(Some(np));
        }
        return Some(proxy);
    }

    let url = normalize_proxy_url(server);
    if url.is_empty() {
        return None;
    }
    match reqwest::Proxy::all(&url) {
        Ok(p) => Some(match no_proxy {
            Some(np) => p.no_proxy(Some(np)),
            None => p,
        }),
        Err(_) => None,
    }
}

/// `host:port` → `http://host:port`; URL yang sudah berskema dibiarkan.
pub fn normalize_proxy_url(raw: &str) -> String {
    let s = raw.trim();
    if s.is_empty() {
        return String::new();
    }
    if s.contains("://") {
        return s.to_string();
    }
    format!("http://{s}")
}

/// Daftar bypass Windows (`a.example;*.b.example;10.*;<local>`) → string `NO_PROXY`.
pub fn bypass_to_no_proxy(bypass: &str) -> String {
    bypass
        .split([';', ','])
        .map(str::trim)
        .filter(|e| !e.is_empty() && *e != "<local>")
        .map(|e| cidr_from_wildcard(e).unwrap_or_else(|| e.replace("*.", "")))
        .collect::<Vec<_>>()
        .join(",")
}

/// `10.*` / `192.168.*` → CIDR; selain pola wildcard angka → None.
fn cidr_from_wildcard(entry: &str) -> Option<String> {
    let parts: Vec<&str> = entry.split('.').collect();
    let wild = parts.iter().position(|p| *p == "*")?;
    if wild == 0 || wild > 3 || parts[wild..].iter().any(|p| *p != "*") {
        return None;
    }
    let mut octets = [0u8; 4];
    for (i, p) in parts[..wild].iter().enumerate() {
        octets[i] = p.parse().ok()?;
    }
    let [a, b, c, d] = octets;
    Some(format!("{a}.{b}.{c}.{d}/{}", wild * 8))
}

/// Setelan proxy manual Windows: (ProxyServer, ProxyOverride).
///
/// `None` bila proxy mati (`ProxyEnable` = 0) atau `ProxyServer` kosong.
/// Di luar Windows, dipakai variabel environment `HTTPS_PROXY`/`HTTP_PROXY`/`ALL_PROXY`
/// sebagai pengganti setelan sistem.
pub fn system_proxy_raw() -> Option<(String, String)> {
    #[cfg(windows)]
    {
        let (enabled, server, bypass) = registry_proxy();
        if !enabled {
            return None;
        }
        let server = server.unwrap_or_default();
        if server.trim().is_empty() {
            return None;
        }
        Some((server, bypass.unwrap_or_default()))
    }
    #[cfg(not(windows))]
    {
        for key in ["HTTPS_PROXY", "https_proxy", "ALL_PROXY", "all_proxy", "HTTP_PROXY", "http_proxy"] {
            if let Ok(v) = std::env::var(key) {
                let v = v.trim().to_string();
                if !v.is_empty() {
                    let bypass = std::env::var("NO_PROXY")
                        .or_else(|_| std::env::var("no_proxy"))
                        .unwrap_or_default();
                    return Some((v, bypass));
                }
            }
        }
        None
    }
}

/// Ringkasan proxy sistem untuk ditampilkan di dialog Options.
pub fn system_proxy_display() -> Option<String> {
    let (server, bypass) = system_proxy_raw()?;
    let bypass = bypass.trim();
    if bypass.is_empty() {
        Some(server)
    } else {
        Some(format!("{server}  (bypass: {bypass})"))
    }
}

#[cfg(windows)]
fn registry_proxy() -> (bool, Option<String>, Option<String>) {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ, REG_DWORD,
        REG_SZ,
    };

    const SUBKEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings";

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn query(hkey: HKEY, name: &str) -> Option<(u32, Vec<u8>)> {
        let name_w = wide(name);
        let mut ty: u32 = 0;
        let mut sz: u32 = 0;
        let err = unsafe {
            RegQueryValueExW(hkey, name_w.as_ptr(), std::ptr::null(), &mut ty, std::ptr::null_mut(), &mut sz)
        };
        if err != 0 {
            return None;
        }
        let mut buf = vec![0u8; sz as usize];
        let err = unsafe {
            RegQueryValueExW(hkey, name_w.as_ptr(), std::ptr::null(), &mut ty, buf.as_mut_ptr(), &mut sz)
        };
        if err != 0 {
            return None;
        }
        buf.truncate(sz as usize);
        Some((ty, buf))
    }

    fn as_string(v: Option<(u32, Vec<u8>)>) -> Option<String> {
        let (ty, buf) = v?;
        if ty != REG_SZ && ty != 1 {
            return None;
        }
        let mut u16s: Vec<u16> = buf
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        while u16s.last() == Some(&0) {
            u16s.pop();
        }
        let s = OsString::from_wide(&u16s).to_string_lossy().into_owned();
        (!s.trim().is_empty()).then_some(s)
    }

    let mut hk: HKEY = std::ptr::null_mut();
    let err = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, wide(SUBKEY).as_ptr(), 0, KEY_READ, &mut hk) };
    if err != 0 {
        return (false, None, None);
    }
    let enabled = match query(hk, "ProxyEnable") {
        Some((ty, buf)) if ty == REG_DWORD && buf.len() >= 4 => {
            u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]) != 0
        }
        _ => false,
    };
    let server = as_string(query(hk, "ProxyServer"));
    let bypass = as_string(query(hk, "ProxyOverride"));
    unsafe { RegCloseKey(hk) };
    (enabled, server, bypass)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_adds_scheme() {
        assert_eq!(normalize_proxy_url("127.0.0.1:8080"), "http://127.0.0.1:8080");
        assert_eq!(normalize_proxy_url("socks5://host:1080"), "socks5://host:1080");
        assert_eq!(normalize_proxy_url("  "), "");
    }

    #[test]
    fn bypass_windows_list_converted() {
        assert_eq!(bypass_to_no_proxy("a.example;*.b.example;<local>"), "a.example,b.example");
        assert_eq!(bypass_to_no_proxy("10.*;192.168.*"), "10.0.0.0/8,192.168.0.0/16");
        assert_eq!(bypass_to_no_proxy(""), "");
    }

    #[test]
    fn per_scheme_proxy_builds() {
        let p = proxy_for("http=1.2.3.4:8080;https=1.2.3.4:8443", "localhost");
        assert!(p.is_some());
        assert!(proxy_for("http://1.2.3.4:8080", "").is_some());
        assert!(proxy_for("", "").is_none());
    }

    #[test]
    fn direct_mode_disables_proxy() {
        // Client harus bisa dibangun pada semua mode tanpa panic.
        let _ = apply_mode(reqwest::Client::builder(), &ProxyMode::Direct);
        let _ = apply_mode(
            reqwest::Client::builder(),
            &ProxyMode::Manual { url: "http://127.0.0.1:1".into(), bypass: String::new() },
        );
        let _ = apply_mode(reqwest::Client::builder(), &ProxyMode::System);
    }

    /// Proxy lokal: mencatat baris permintaan pertama lalu membalas 200.
    async fn spawn_counting_proxy() -> (String, tokio::sync::oneshot::Receiver<String>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 2048];
            let n = sock.read(&mut buf).await.unwrap_or(0);
            let first = String::from_utf8_lossy(&buf[..n])
                .lines()
                .next()
                .unwrap_or("")
                .to_string();
            let _ = tx.send(first);
            let _ = sock
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
                .await;
            let _ = sock.shutdown().await;
        });
        (format!("http://{addr}"), rx)
    }

    #[tokio::test]
    async fn manual_proxy_carries_request() {
        let (proxy_url, rx) = spawn_counting_proxy().await;
        let client = apply_mode(
            reqwest::Client::builder(),
            &ProxyMode::Manual { url: proxy_url, bypass: String::new() },
        )
        .build()
        .unwrap();
        let res = client.get("http://example.invalid/file.bin").send().await.unwrap();
        assert_eq!(res.status().as_u16(), 200);
        let line = rx.await.unwrap();
        assert!(
            line.contains("GET http://example.invalid/file.bin"),
            "proxy menerima: {line}"
        );
    }

    #[tokio::test]
    async fn manual_bypass_skips_proxy() {
        let (proxy_url, rx) = spawn_counting_proxy().await;
        let client = apply_mode(
            reqwest::Client::builder(),
            &ProxyMode::Manual { url: proxy_url, bypass: "127.0.0.1".into() },
        )
        .build()
        .unwrap();
        // Bypass cocok => koneksi langsung; port 1 mati, jadi gagal tanpa menyentuh proxy.
        let res = client
            .get("http://127.0.0.1:1/file.bin")
            .timeout(std::time::Duration::from_secs(3))
            .send()
            .await;
        assert!(res.is_err());
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(500), rx).await.is_err(),
            "proxy tidak boleh dihubungi"
        );
    }

    #[tokio::test]
    async fn direct_mode_never_uses_proxy() {
        let (proxy_url, rx) = spawn_counting_proxy().await;
        // Mode Direct mengabaikan setelan manual yang tersimpan.
        set(ProxyMode::Manual { url: proxy_url, bypass: String::new() });
        let client = apply_mode(reqwest::Client::builder(), &ProxyMode::Direct)
            .build()
            .unwrap();
        let res = client
            .get("http://127.0.0.1:1/file.bin")
            .timeout(std::time::Duration::from_secs(3))
            .send()
            .await;
        assert!(res.is_err());
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(500), rx).await.is_err(),
            "proxy tidak boleh dihubungi pada mode direct"
        );
        set(ProxyMode::System);
    }

    #[test]
    fn system_proxy_reads_registry_without_panic() {
        // Tidak mengubah setelan: hanya memastikan pembacaan registry aman.
        let _ = system_proxy_raw();
        let _ = system_proxy_display();
    }
}
