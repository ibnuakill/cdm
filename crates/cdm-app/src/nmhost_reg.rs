//! Pendaftaran otomatis native messaging host untuk Chrome / Edge / Brave.
//!
//! Extension CDM memakai `key` tetap di manifest, jadi ID-nya selalu
//! `indeoonbkjgpdedijmjfbkcakbjdmiib` — baik saat di-load unpacked maupun
//! kalau nanti dirilis di Chrome Web Store. Karena itu CDM bisa menulis sendiri
//! manifest host + registry key-nya saat aplikasi pertama kali jalan, tanpa
//! langkah manual.
//!
//! Edge Add-ons memberi ID sendiri untuk paket yang sama (Edge tidak memakai
//! `key` manifest untuk item dari store). ID tambahan itu dibaca dari
//! `config.json` (`extension_ids`) dan ikut ditulis ke `allowed_origins`.

use std::path::PathBuf;

/// ID ekstensi CDM (diturunkan dari `key` di extension/manifest.json).
pub const EXTENSION_ID: &str = "indeoonbkjgpdedijmjfbkcakbjdmiib";
/// Nama host native messaging.
pub const HOST_NAME: &str = "com.cdm.nmhost";

/// Lokasi manifest host: `%APPDATA%\cdm\com.cdm.nmhost.json`.
pub fn manifest_path() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .or_else(|| std::env::var_os("XDG_DATA_HOME"))
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("cdm").join(format!("{HOST_NAME}.json"))
}

/// ID ekstensi tambahan (mis. dari Edge Add-ons) yang diizinkan memakai host ini.
fn extra_extension_ids() -> Vec<String> {
    let cfg = cdm_core::store::load_config_sync();
    cfg.extension_ids
        .iter()
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty() && s != EXTENSION_ID)
        .collect()
}

fn manifest_json(exe: &std::path::Path, extras: &[String]) -> String {
    // Path Windows perlu di-escape untuk JSON.
    let exe_str = exe.display().to_string().replace('\\', "\\\\");
    let mut origins = vec![format!("chrome-extension://{EXTENSION_ID}/")];
    for id in extras {
        origins.push(format!("chrome-extension://{id}/"));
    }
    let origins = origins
        .iter()
        .map(|o| format!("\"{o}\""))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "{{\n  \"name\": \"{HOST_NAME}\",\n  \"description\": \"Central Download Manager (CDM) Native Messaging Host\",\n  \"path\": \"{exe_str}\",\n  \"type\": \"stdio\",\n  \"allowed_origins\": [{origins}]\n}}\n"
    )
}

/// Tulis manifest host (kalau belum ada / path exe berubah) lalu daftarkan
/// registry key untuk browser yang terpasang. Aman dipanggil setiap startup.
pub fn ensure_registered() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("current_exe: {e}"))?;
    let path = manifest_path();
    let want = manifest_json(&exe, &extra_extension_ids());

    let existing = std::fs::read_to_string(&path).unwrap_or_default();
    if existing != want {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("create dir: {e}"))?;
        }
        std::fs::write(&path, want).map_err(|e| format!("tulis manifest: {e}"))?;
    }

    register_windows(&path)?;
    Ok(())
}

#[cfg(windows)]
fn register_windows(manifest: &std::path::Path) -> Result<(), String> {
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
        KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ,
    };

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    // Chrome, Edge, Brave, Vivaldi, Chromium — ditulis semua; browser yang tidak
    // terpasang hanya menyimpan key yang tidak terpakai.
    const ROOTS: [&str; 5] = [
        "Software\\Google\\Chrome\\NativeMessagingHosts",
        "Software\\Microsoft\\Edge\\NativeMessagingHosts",
        "Software\\BraveSoftware\\Brave-Browser\\NativeMessagingHosts",
        "Software\\Vivaldi\\NativeMessagingHosts",
        "Software\\Chromium\\NativeMessagingHosts",
    ];

    let value = wide(&manifest.display().to_string());
    let bytes = (value.len() - 1) * 2;
    let mut first_err: Option<String> = None;

    for root in ROOTS {
        let sub = wide(&format!("{root}\\{HOST_NAME}"));
        let mut hkey: HKEY = std::ptr::null_mut();
        let err = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                sub.as_ptr(),
                0,
                std::ptr::null_mut(),
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                std::ptr::null(),
                &mut hkey,
                std::ptr::null_mut(),
            )
        };
        if err != 0 {
            first_err.get_or_insert(format!("RegCreateKeyExW {root} gagal (kode {err})"));
            continue;
        }
        let err = unsafe {
            RegSetValueExW(
                hkey,
                std::ptr::null(),
                0,
                REG_SZ,
                value.as_ptr() as *const u8,
                bytes as u32,
            )
        };
        unsafe { RegCloseKey(hkey) };
        if err != 0 {
            first_err.get_or_insert(format!("RegSetValueExW {root} gagal (kode {err})"));
        }
    }

    match first_err {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

#[cfg(not(windows))]
fn register_windows(_manifest: &std::path::Path) -> Result<(), String> {
    // Di luar Windows, manifest cukup ditulis; user mengarahkan browsernya sendiri.
    Ok(())
}
