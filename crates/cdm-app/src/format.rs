use std::path::PathBuf;

pub fn default_download_dir() -> String {
    if let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) {
        let downloads = PathBuf::from(home).join("Downloads");
        return downloads.to_string_lossy().into_owned();
    }
    ".".to_string()
}

pub fn infer_filename_from_url(url: &str) -> String {
    url.split('?')
        .next()
        .and_then(|base| base.rsplit('/').next())
        .filter(|name| !name.is_empty())
        .map(sanitize_filename)
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "download.bin".to_string())
}

/// Ambil satu komponen path saja; tolak nama kosong / `.` / `..`.
pub fn sanitize_filename(name: &str) -> String {
    let base = name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(name)
        .trim()
        .trim_matches('"')
        .trim_matches('.');
    if base.is_empty() || base == "." || base == ".." {
        String::new()
    } else {
        base.to_string()
    }
}

pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut value = bytes as f64;
    let mut unit_idx = 0;

    while value >= 1024.0 && unit_idx < UNITS.len() - 1 {
        value /= 1024.0;
        unit_idx += 1;
    }

    if unit_idx == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.2} {}", UNITS[unit_idx])
    }
}

pub fn format_speed(bps: u64) -> String {
    format!("{}/s", format_bytes(bps))
}

pub fn format_eta(downloaded: u64, total: Option<u64>, speed_bps: u64) -> String {
    let Some(total) = total else {
        return "--".into();
    };
    if speed_bps == 0 || downloaded >= total {
        return "--".into();
    }

    let secs = (total - downloaded) / speed_bps;
    let mins = secs / 60;
    let hours = mins / 60;

    if hours > 0 {
        format!("{}j {}m", hours, mins % 60)
    } else if mins > 0 {
        format!("{}m {}d", mins, secs % 60)
    } else {
        format!("{secs}d")
    }
}

pub fn truncate_text(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        return text.to_string();
    }
    let truncated: String = text.chars().take(max_chars.saturating_sub(3)).collect();
    format!("{truncated}...")
}
