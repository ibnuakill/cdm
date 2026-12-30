//! Unduhan DASH VOD sederhana: MPD statis dengan `SegmentTemplate`
//! (`$Number$`/`$Time$`, `SegmentTimeline` atau durasi tetap), `SegmentList`,
//! atau file tunggal via `BaseURL`. DRM belum didukung.

use crate::error::DownloadError;
use crate::model::{DownloadEvent, DownloadTask};
use reqwest::Url;
use tokio::sync::watch;

pub fn is_dash_url(url: &str) -> bool {
    Url::parse(url)
        .ok()
        .map(|u| u.path().to_ascii_lowercase().ends_with(".mpd"))
        .unwrap_or(false)
}

fn attr(tag: &str, name: &str) -> Option<String> {
    let needle = format!(" {name}=\"");
    let idx = tag.find(&needle)?;
    let rest = &tag[idx + needle.len()..];
    rest.find('"').map(|end| rest[..end].to_string())
}

fn open_tag<'a>(text: &'a str, tag: &str) -> Option<&'a str> {
    let mut pos = 0;
    let open = format!("<{tag}");
    while let Some(rel) = text[pos..].find(&open) {
        let start = pos + rel;
        let after = start + open.len();
        match text[after..].chars().next() {
            Some(c) if c == ' ' || c == '\t' || c == '\r' || c == '\n' || c == '>' || c == '/' => {}
            _ => {
                pos = after;
                continue;
            }
        }
        let rest = &text[start..];
        let gt = rest.find('>')?;
        return Some(&rest[..=gt]);
    }
    None
}

fn scan_blocks<'a>(text: &'a str, tag: &str) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut pos = 0;
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    while let Some(rel) = text[pos..].find(&open) {
        let start = pos + rel;
        let after = start + open.len();
        match text[after..].chars().next() {
            Some(c) if c == ' ' || c == '\t' || c == '\r' || c == '\n' || c == '>' || c == '/' => {}
            _ => {
                pos = after;
                continue;
            }
        }
        let rest = &text[start..];
        let Some(gt) = rest.find('>') else {
            break;
        };
        let full_len = if rest[..gt].ends_with('/') {
            gt + 1
        } else {
            match rest[gt..].find(&close) {
                Some(end) => gt + end + close.len(),
                None => gt + 1,
            }
        };
        out.push(&rest[..full_len]);
        pos = start + full_len.max(1);
    }
    out
}

fn base_url_of(text: &str) -> Option<String> {
    let start = text.find("<BaseURL")?;
    let rest = &text[start..];
    let gt = rest.find('>')?;
    let after_open = &rest[gt + 1..];
    let close = after_open.find("</BaseURL>")?;
    let value = after_open[..close].trim();
    if value.is_empty() {
        None
    } else {
        Some(value.to_string())
    }
}

fn scope_base(scope: &str, child_tag: &str) -> Option<String> {
    let cut = scope
        .find(&format!("<{child_tag}"))
        .unwrap_or(scope.len());
    base_url_of(&scope[..cut])
}

fn resolve_base(current: &Url, base: Option<&str>) -> Option<Url> {
    let base = base?;
    let trimmed = base.trim();
    if trimmed.is_empty() {
        None
    } else {
        current.join(trimmed).ok()
    }
}

fn replace_var(template: &str, name: &str, value: u64) -> String {
    let marker = format!("${name}");
    let mut out = String::new();
    let mut rest = template;
    while let Some(i) = rest.find(&marker) {
        out.push_str(&rest[..i]);
        let after = &rest[i + marker.len()..];
        if let Some(tail) = after.strip_prefix('$') {
            out.push_str(&value.to_string());
            rest = tail;
        } else if let Some(tail) = after.strip_prefix('%') {
            if let Some(dpos) = tail.find('d') {
                if let Some(tail2) = tail[dpos + 1..].strip_prefix('$') {
                    let spec = &tail[..dpos];
                    let width: usize = spec.trim_start_matches('0').parse().unwrap_or(spec.len());
                    if spec.starts_with('0') {
                        out.push_str(&format!("{value:0width$}"));
                    } else {
                        out.push_str(&format!("{value:width$}"));
                    }
                    rest = tail2;
                    continue;
                }
            }
            out.push_str(&marker);
            rest = after;
        } else {
            out.push_str(&marker);
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

fn fill_template(
    template: &str,
    rep_id: &str,
    bandwidth: &str,
    number: u64,
    time: u64,
) -> String {
    let s = template
        .replace("$RepresentationID$", rep_id)
        .replace("$Bandwidth$", bandwidth);
    let s = replace_var(&s, "Number", number);
    replace_var(&s, "Time", time)
}

fn parse_iso_duration(text: &str) -> Option<f64> {
    let rest = text.trim().strip_prefix("PT").or_else(|| text.trim().strip_prefix("P"))?;
    let mut total = 0.0f64;
    let mut num = String::new();
    for ch in rest.chars() {
        if ch.is_ascii_digit() || ch == '.' {
            num.push(ch);
        } else {
            let value: f64 = num.parse().ok()?;
            num.clear();
            match ch {
                'H' => total += value * 3600.0,
                'M' => total += value * 60.0,
                'S' => total += value,
                'D' => total += value * 86400.0,
                _ => return None,
            }
        }
    }
    if !num.is_empty() {
        return None;
    }
    Some(total)
}

struct DashPlan {
    init: Option<Url>,
    segments: Vec<Url>,
    mime: String,
}

fn build_plan(mpd_url: &Url, doc: &str) -> Result<DashPlan, DownloadError> {
    if doc.contains("<ContentProtection") {
        return Err(DownloadError::Unsupported("DASH terenkripsi/DRM".into()));
    }
    let top_end = doc.find("<Period").unwrap_or(doc.len());
    let top = &doc[..top_end];
    let period = scan_blocks(doc, "Period")
        .into_iter()
        .next()
        .unwrap_or(doc);
    let adaps = scan_blocks(period, "AdaptationSet");
    let scopes: Vec<&str> = if adaps.is_empty() {
        vec![period]
    } else {
        adaps
    };

    let mut best: Option<((bool, u64), &str, &str)> = None;
    for adapt in &scopes {
        let a_open = open_tag(adapt, "AdaptationSet").unwrap_or(adapt);
        let a_video = attr(a_open, "contentType").as_deref() == Some("video")
            || attr(a_open, "mimeType")
                .map(|m| m.starts_with("video/"))
                .unwrap_or(false);
        for rep in scan_blocks(adapt, "Representation") {
            let r_open = open_tag(rep, "Representation").unwrap_or(rep);
            let bw: u64 = attr(r_open, "bandwidth")
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            let video = a_video
                || attr(r_open, "mimeType")
                    .or_else(|| attr(a_open, "mimeType"))
                    .map(|m| m.starts_with("video/"))
                    .unwrap_or(false);
            let key = (video, bw);
            if best.as_ref().map(|(k, _, _)| key > *k).unwrap_or(true) {
                best = Some((key, adapt, rep));
            }
        }
    }
    let Some((_, adapt, rep)) = best else {
        return Err(DownloadError::Unsupported(
            "MPD tanpa Representation yang dikenali".into(),
        ));
    };
    let a_open = open_tag(adapt, "AdaptationSet").unwrap_or(adapt);
    let r_open = open_tag(rep, "Representation").unwrap_or(rep);
    let rep_id = attr(r_open, "id").unwrap_or_default();
    let bandwidth = attr(r_open, "bandwidth").unwrap_or_default();
    let mime = attr(r_open, "mimeType")
        .or_else(|| attr(a_open, "mimeType"))
        .unwrap_or_default();

    let mut base = mpd_url.clone();
    let top_base = base_url_of(top);
    for candidate in [
        top_base.clone(),
        scope_base(period, "AdaptationSet"),
        scope_base(adapt, "Representation"),
        base_url_of(rep),
    ] {
        if let Some(next) = resolve_base(&base, candidate.as_deref()) {
            base = next;
        }
    }

    // SegmentTemplate (warisan: Representation -> AdaptationSet -> Period)
    let template_tag = [rep, adapt, period]
        .iter()
        .find_map(|scope| open_tag(scope, "SegmentTemplate"));
    if let Some(tag) = template_tag {
        let media = attr(tag, "media");
        if let Some(media_tpl) = media {
            let init_tpl = attr(tag, "initialization");
            let start_number: u64 = attr(tag, "startNumber")
                .and_then(|s| s.parse().ok())
                .unwrap_or(1);
            let timescale: u64 = attr(tag, "timescale")
                .and_then(|s| s.parse().ok())
                .filter(|v| *v > 0)
                .unwrap_or(1);
            let duration: Option<u64> = attr(tag, "duration").and_then(|s| s.parse().ok());

            let mut numbers: Vec<u64> = Vec::new();
            let mut times: Vec<u64> = Vec::new();
            let timeline = [rep, adapt, period]
                .iter()
                .find_map(|scope| scan_blocks(scope, "SegmentTimeline").into_iter().next());
            if let Some(tl) = timeline {
                let mut cur_t: u64 = 0;
                for s_tag in scan_blocks(tl, "S") {
                    if let Some(t) = attr(s_tag, "t").and_then(|v| v.parse::<u64>().ok()) {
                        cur_t = t;
                    }
                    let d = attr(s_tag, "d")
                        .and_then(|v| v.parse::<u64>().ok())
                        .unwrap_or(0);
                    if d == 0 {
                        continue;
                    }
                    let r: i64 = attr(s_tag, "r")
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(0);
                    if r < 0 {
                        return Err(DownloadError::Unsupported(
                            "DASH SegmentTimeline r=-1 (dinamis)".into(),
                        ));
                    }
                    for _ in 0..=r.min(100_000) {
                        times.push(cur_t);
                        cur_t = cur_t.saturating_add(d);
                        if times.len() > 100_000 {
                            break;
                        }
                    }
                }
                for i in 0..times.len() as u64 {
                    numbers.push(start_number + i);
                }
            } else if let Some(seg_dur) = duration.filter(|d| *d > 0) {
                let period_open = open_tag(period, "Period").unwrap_or(period);
                let total_secs = attr(period_open, "duration")
                    .or_else(|| attr(open_tag(doc, "MPD").unwrap_or(""), "mediaPresentationDuration"))
                    .and_then(|s| parse_iso_duration(&s))
                    .ok_or_else(|| {
                        DownloadError::Unsupported(
                            "DASH SegmentTemplate tanpa durasi total".into(),
                        )
                    })?;
                let total_units = total_secs * timescale as f64;
                let seg_count = (total_units / seg_dur as f64).ceil() as u64;
                if seg_count == 0 || seg_count > 100_000 {
                    return Err(DownloadError::Unsupported(
                        "jumlah segmen DASH tidak masuk akal".into(),
                    ));
                }
                for i in 0..seg_count {
                    numbers.push(start_number + i);
                    times.push(i * seg_dur);
                }
            } else {
                return Err(DownloadError::Unsupported(
                    "DASH SegmentTemplate tanpa SegmentTimeline/duration".into(),
                ));
            }

            let init = match init_tpl {
                Some(tpl) => {
                    let filled = fill_template(
                        &tpl,
                        &rep_id,
                        &bandwidth,
                        numbers.first().copied().unwrap_or(start_number),
                        times.first().copied().unwrap_or(0),
                    );
                    Some(base.join(&filled).map_err(|e| {
                        DownloadError::Unsupported(format!("URL init DASH tidak valid: {e}"))
                    })?)
                }
                None => None,
            };
            let mut segments = Vec::with_capacity(numbers.len());
            for (i, number) in numbers.iter().enumerate() {
                let time = times.get(i).copied().unwrap_or(0);
                let filled = fill_template(&media_tpl, &rep_id, &bandwidth, *number, time);
                let url = base.join(&filled).map_err(|e| {
                    DownloadError::Unsupported(format!("URL segmen DASH tidak valid: {e}"))
                })?;
                segments.push(url);
            }
            return Ok(DashPlan {
                init,
                segments,
                mime,
            });
        }
    }

    // SegmentList
    let seglist = [rep, adapt, period]
        .iter()
        .find_map(|scope| scan_blocks(scope, "SegmentList").into_iter().next());
    if let Some(tag) = seglist {
        let init = open_tag(tag, "Initialization")
            .and_then(|t| attr(t, "sourceURL"))
            .map(|u| {
                base.join(&u)
                    .map_err(|e| DownloadError::Unsupported(format!("URL init DASH tidak valid: {e}")))
            })
            .transpose()?;
        let mut segments = Vec::new();
        for su in scan_blocks(tag, "SegmentURL") {
            if let Some(media) = attr(su, "media") {
                let url = base.join(&media).map_err(|e| {
                    DownloadError::Unsupported(format!("URL segmen DASH tidak valid: {e}"))
                })?;
                segments.push(url);
            }
        }
        if !segments.is_empty() {
            return Ok(DashPlan {
                init,
                segments,
                mime,
            });
        }
    }

    // File tunggal via BaseURL (tanpa SegmentTemplate/SegmentList)
    let has_base = scope_base(rep, "SegmentBase").is_some()
        || base_url_of(rep).is_some()
        || scope_base(adapt, "Representation").is_some()
        || scope_base(period, "AdaptationSet").is_some()
        || top_base.is_some();
    if has_base && base != *mpd_url {
        return Ok(DashPlan {
            init: None,
            segments: vec![base],
            mime,
        });
    }
    Err(DownloadError::Unsupported(
        "MPD tidak dikenali (hanya segmentasi statis)".into(),
    ))
}

pub async fn download_dash(
    task: &mut DownloadTask,
    event_tx: &tokio::sync::broadcast::Sender<DownloadEvent>,
    cancel_rx: watch::Receiver<bool>,
) -> Result<(), DownloadError> {
    if *cancel_rx.borrow() {
        return Err(DownloadError::Paused);
    }
    let mpd_url = Url::parse(task.url.trim()).map_err(|e| {
        DownloadError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("URL DASH tidak valid: {e}"),
        ))
    })?;
    let ua = task
        .user_agent
        .clone()
        .unwrap_or_else(|| format!("CDM/{}", env!("CARGO_PKG_VERSION")));
    let client = crate::engine::build_task_client(&ua, task.referrer.as_deref());
    let resp = client.get(mpd_url.clone()).send().await?;
    if !resp.status().is_success() {
        return Err(DownloadError::UnexpectedStatus(resp.status()));
    }
    let text = resp.text().await?;
    let plan = build_plan(&mpd_url, &text)?;
    let lower = task.filename.to_ascii_lowercase();
    let ext = if lower.is_empty() || lower.ends_with(".mpd") {
        Some(if plan.mime.starts_with("video/webm") {
            "webm"
        } else {
            "mp4"
        })
    } else {
        None
    };
    crate::hls::download_plan(
        task,
        &client,
        plan.init.as_ref(),
        &plan.segments,
        ext,
        event_tx,
        cancel_rx,
    )
    .await
}
