#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod autostart;
mod disk;
mod format;
mod ipc;
mod nmhost;
mod nmhost_reg;
mod options;
mod preview;
mod scheduler;
mod theme;

use cdm_core::store::{
    default_state_path, load_config_sync, load_tasks, save_config_sync, save_tasks, AppConfig,
    SiteRule,
};
use cdm_core::ProbeResult;
use cdm_core::{DownloadEvent, DownloadManager, DownloadStatus, DownloadTask, EngineConfig};
use cdm_ipc::AddDownloadRequest;
use format::{
    default_download_dir, format_bytes, format_eta, format_speed, infer_filename_from_url,
    sanitize_filename, truncate_text,
};
use iced::futures::channel::mpsc;
use iced::futures::SinkExt;
use iced::widget::{
    button, checkbox, column, container, horizontal_rule, mouse_area, pick_list, progress_bar,
    row, scrollable, text, text_input,
};
use iced::{Alignment, Element, Length, Subscription, Task, Theme};
use std::path::PathBuf;
use std::sync::Arc;
use uuid::Uuid;

pub fn main() -> iced::Result {
    // Chrome/Edge/Brave memanggil exe ini dengan argumen origin ekstensi
    // (chrome-extension://<id>/) — mode native messaging, bukan GUI.
    let args: Vec<String> = std::env::args().skip(1).collect();
    if nmhost::is_nmhost_invocation(&args) {
        let _ = nmhost::run();
        std::process::exit(0);
    }
    iced::application("Central Download Manager", CdmApp::update, CdmApp::view)
        .theme(|app| app.theme())
        .font(include_bytes!("../assets/MaterialIcons-Regular.ttf").as_slice())
        .window(iced::window::Settings {
            size: iced::Size::new(1050.0, 640.0),
            icon: window_icon(),
            ..Default::default()
        })
        .subscription(CdmApp::subscription)
        .run_with(CdmApp::new)
}

/// Logo aplikasi (gear + panah download) untuk titlebar/taskbar.
fn window_icon() -> Option<iced::window::Icon> {
    const RAW: &[u8] = include_bytes!("../assets/icon_64.rgba");
    iced::window::icon::from_rgba(RAW.to_vec(), 64, 64).ok()
}


const ICON_FONT: &str = "Material Icons";

fn group_icon(g: StatusGroup) -> &'static str {
    match g {
        StatusGroup::All => "\u{e2c8}",
        StatusGroup::Unfinished => "\u{e03b}",
        StatusGroup::Finished => "\u{e86c}",
    }
}
const MENU_W: f32 = 84.0;
const MENUBAR_PAD_X: u16 = 6;

// Kolom tabel: dipakai header DAN row supaya sejajar.
const COL_SRC: f32 = 56.0;
const COL_Q: f32 = 28.0;
const COL_SIZE: f32 = 70.0;
const COL_STATUS: f32 = 84.0;
const COL_ETA: f32 = 62.0;
const COL_RATE: f32 = 82.0;
const COL_UP: f32 = 82.0;
const COL_PEERS: f32 = 42.0;
const COL_ACT: f32 = 62.0;
const COL_FILE: f32 = 150.0;
const ROW_PAD_X: u16 = 10;
const ROW_SPACING: f32 = 4.0;
/// Lebar total tabel (semua kolom + spacing + padding) untuk scroll horizontal.
const TABLE_W: f32 = COL_SRC + COL_FILE + COL_Q + COL_SIZE + COL_STATUS + COL_ETA + COL_RATE
    + COL_UP + COL_PEERS + COL_ACT + ROW_SPACING * 18.0 + 9.0 + ROW_PAD_X as f32 * 2.0;

fn icon(cp: &'static str, size: f32) -> iced::widget::Text<'static> {
    text(cp).size(size).font(iced::Font::with_name(ICON_FONT))
}

/// Ambil URL http(s) pertama dari teks (klip clipboard, file .url/.txt).
fn find_first_url(text: &str) -> Option<String> {
    find_all_urls(text).into_iter().next()
}

/// Ambil semua URL http(s) unik dari teks, urutan kemunculan dipertahankan.
fn find_all_urls(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for tok in text.split_whitespace() {
        if tok.starts_with("http://") || tok.starts_with("https://") {
            let trimmed = tok.trim_end_matches(['.', ',', ';', ':', ')', ']', '}', '"', '\'']);
            if trimmed.len() > 10 && !out.iter().any(|u| u == trimmed) {
                out.push(trimmed.to_string());
            }
        }
    }
    out
}

/// Kunci sortir baris tabel: (angka, teks) agar semua kolom bisa dibandingkan.
fn sort_key(item: &DownloadItem, col: usize) -> (u64, String) {
    let task = &item.task;
    match col {
        0 => (
            0,
            if item.is_torrent { "torrent".into() } else { "web".into() },
        ),
        1 => (0, task.filename.to_lowercase()),
        3 => (task.total_bytes.unwrap_or(0), String::new()),
        4 => {
            let rank = match task.status {
                DownloadStatus::Queued => 0,
                DownloadStatus::Probing => 1,
                DownloadStatus::Downloading => 2,
                DownloadStatus::Paused => 3,
                DownloadStatus::Completed => 4,
                DownloadStatus::Failed(_) => 5,
            };
            (rank, String::new())
        }
        5 => {
            let eta = match &task.status {
                DownloadStatus::Downloading if item.speed_bps > 0 => {
                    if let Some(total) = task.total_bytes {
                        total.saturating_sub(task.downloaded_bytes) / item.speed_bps
                    } else {
                        u64::MAX
                    }
                }
                _ => u64::MAX,
            };
            (eta, String::new())
        }
        6 => (item.speed_bps, String::new()),
        7 => (item.upload_bps, String::new()),
        8 => (item.peers as u64, String::new()),
        _ => (0, String::new()),
    }
}

// ─── File Categories ─────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FileCategory {
    All,
    Compressed,
    Documents,
    Music,
    Programs,
    Video,
    Torrents,
    Other,
}

impl FileCategory {
    const ALL: [Self; 8] = [
        Self::All, Self::Compressed, Self::Documents, Self::Music,
        Self::Programs, Self::Video, Self::Torrents, Self::Other,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::All => "All Downloads",
            Self::Compressed => "Compressed",
            Self::Documents => "Documents",
            Self::Music => "Music",
            Self::Programs => "Programs",
            Self::Video => "Video",
            Self::Torrents => "Torrents",
            Self::Other => "Other",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Self::All => "\u{e2c8}",
            Self::Compressed => "\u{eb2c}",
            Self::Documents => "\u{e873}",
            Self::Music => "\u{e405}",
            Self::Programs => "\u{e8b8}",
            Self::Video => "\u{e02c}",
            Self::Torrents => "\u{e896}",
            Self::Other => "\u{e2bc}",
        }
    }

    fn matches(self, filename: &str, is_torrent: bool) -> bool {
        if self == Self::Torrents {
            return is_torrent;
        }
        if is_torrent {
            return self == Self::All;
        }
        let ext = filename.rsplit('.').next().unwrap_or("").to_lowercase();
        match self {
            Self::All => true,
            Self::Compressed => matches!(ext.as_str(), "zip" | "rar" | "7z" | "tar" | "gz" | "xz" | "bz2"),
            Self::Documents => matches!(ext.as_str(), "pdf" | "doc" | "docx" | "txt" | "xls" | "xlsx" | "ppt"),
            Self::Music => matches!(ext.as_str(), "mp3" | "flac" | "aac" | "ogg" | "wav" | "m4a"),
            Self::Programs => matches!(ext.as_str(), "exe" | "msi" | "apk" | "deb" | "rpm" | "dmg"),
            Self::Video => matches!(ext.as_str(), "mp4" | "mkv" | "avi" | "mov" | "webm" | "flv" | "ts"),
            Self::Torrents => is_torrent,
            Self::Other => !Self::Compressed.matches(filename, false)
                && !Self::Documents.matches(filename, false)
                && !Self::Music.matches(filename, false)
                && !Self::Programs.matches(filename, false)
                && !Self::Video.matches(filename, false),
        }
    }
}

impl std::fmt::Display for FileCategory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

// ─── Status Filter (tree section) ────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum StatusGroup {
    All,
    Unfinished,
    Finished,
}

impl StatusGroup {
    const ALL: [Self; 3] = [Self::All, Self::Unfinished, Self::Finished];

    fn label(self) -> &'static str {
        match self {
            Self::All => "All Downloads",
            Self::Unfinished => "Unfinished",
            Self::Finished => "Finished",
        }
    }

    fn matches_status(self, status: &DownloadStatus) -> bool {
        match self {
            Self::All => true,
            Self::Unfinished => !matches!(status, DownloadStatus::Completed),
            Self::Finished => matches!(status, DownloadStatus::Completed),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SidebarItem {
    group: StatusGroup,
    cat: FileCategory,
}

impl SidebarItem {
    fn matches_task(&self, task: &DownloadTask, is_torrent: bool) -> bool {
        self.group.matches_status(&task.status) && self.cat.matches(&task.filename, is_torrent)
    }
}

// ─── Speed Limit ──────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SpeedLimitOption {
    Unlimited,
    Kb512,
    Mb1,
    Mb5,
}

impl SpeedLimitOption {
    const ALL: [Self; 4] = [Self::Unlimited, Self::Kb512, Self::Mb1, Self::Mb5];
    fn as_bps(self) -> Option<u64> {
        match self {
            Self::Unlimited => None,
            Self::Kb512 => Some(512 * 1024),
            Self::Mb1 => Some(1024 * 1024),
            Self::Mb5 => Some(5 * 1024 * 1024),
        }
    }
    fn from_bps(bps: Option<u64>) -> Self {
        match bps {
            None | Some(0) => Self::Unlimited,
            Some(v) if v == 512 * 1024 => Self::Kb512,
            Some(v) if v == 1024 * 1024 => Self::Mb1,
            Some(v) if v == 5 * 1024 * 1024 => Self::Mb5,
            Some(_) => Self::Kb512,
        }
    }
}

impl std::fmt::Display for SpeedLimitOption {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unlimited => write!(f, "Unlimited"),
            Self::Kb512 => write!(f, "512 KB/s"),
            Self::Mb1 => write!(f, "1 MB/s"),
            Self::Mb5 => write!(f, "5 MB/s"),
        }
    }
}

// ─── App State ────────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
struct DownloadItem {
    task: DownloadTask,
    speed_bps: u64,
    is_torrent: bool,
    upload_bps: u64,
    peers: u32,
}

#[derive(Debug, Clone)]
struct InfoDialog {
    url: String,
    filename: String,
    save_dir: String,
    category: FileCategory,
    remember: bool,
    description: String,
    size: Option<u64>,
    supports_range: bool,
    free_bytes: Option<u64>,
    probing: bool,
    error: Option<String>,
    probed_url: String,
    filename_touched: bool,
    /// User menekan Start sebelum probe selesai: lanjutkan otomatis setelah probe.
    pending_start: bool,
    /// Kualitas YouTube yang dipilih dari panel ekstensi (itag).
    itag: Option<u32>,
    /// User-Agent browser dari ekstensi (bila task berasal dari sana).
    user_agent: Option<String>,
    /// Halaman asal (Referer) dari ekstensi.
    referrer: Option<String>,
    etag: Option<String>,
    last_modified: Option<String>,
    server_checksum: Option<String>,
    /// Mirror URL opsional (dipisah spasi).
    mirrors: String,
}

#[derive(Debug, Clone)]
struct InfoProbeOutcome {
    url: String,
    result: Result<ProbeResult, String>,
}

#[derive(Debug, Clone)]
struct DeleteConfirm {
    /// Satu atau beberapa task yang akan dihapus (multi-select / semua selesai).
    ids: Vec<Uuid>,
    name: String,
    path: PathBuf,
    has_file: bool,
}

/// Modal clipboard multi-link: daftar URL dengan centang.
#[derive(Debug, Clone)]
struct ClipGrab {
    urls: Vec<(String, bool)>,
}

/// Dialog rename/move untuk task selesai atau yang masih antre.
#[derive(Debug, Clone)]
struct RenameDialog {
    id: Uuid,
    filename: String,
    save_dir: String,
}

struct CdmApp {
    manager: Arc<DownloadManager>,
    torrents: Arc<cdm_core::TorrentManager>,
    delete_confirm: Option<DeleteConfirm>,
    state_path: PathBuf,
    config: AppConfig,
    info: Option<InfoDialog>,
    tasks: Vec<DownloadItem>,
    selected: SidebarItem,
    speed_limit: SpeedLimitOption,
    url_input: String,
    save_dir_input: String,
    show_add_bar: bool,
    show_add_torrent: bool,
    torrent_input: String,
    error_banner: Option<String>,
    open_menu: Option<MenuKind>,
    show_about: bool,
    autostart: bool,
    options: options::OptionsState,
    scheduler: scheduler::SchedulerState,
    preview: preview::PreviewState,
    filter_column: Option<usize>,
    filter_text: String,
    selected_task: Option<Uuid>,
    /// Saat diciutkan: hanya header "All Downloads" yang tampil.
    collapsed: bool,
    /// Grup sidebar yang sedang terbuka (chevron turun).
    expanded: std::collections::HashSet<StatusGroup>,
    queue_running: bool,
    /// Pesan singkat di status bar (mis. "Selesai: file.zip"), hilang setelah beberapa detik.
    status_message: Option<(String, std::time::Instant)>,
    /// Sort aktif: (indeks kolom, naik?).
    sort: Option<(usize, bool)>,
    /// Teks clipboard terakhir (untuk pendeteksi URL otomatis).
    last_clipboard: Option<String>,
    /// Penghitung tick untuk polling clipboard (tiap 2 detik).
    clip_ticks: u32,
    /// Posisi kursor terakhir (dipakai saat membuka menu konteks).
    cursor: iced::Point,
    /// Menu konteks aktif: (baris target, posisi). `None` = area kosong tabel.
    context_menu: Option<(Option<Uuid>, iced::Point)>,
    /// Multi-select baris (Ctrl+klik toggle, Shift+klik rentang).
    multi_select: std::collections::HashSet<Uuid>,
    select_anchor: Option<Uuid>,
    modifiers: iced::keyboard::Modifiers,
    /// Modal clipboard multi-link.
    clip_grab: Option<ClipGrab>,
    /// Dialog rename/move.
    rename: Option<RenameDialog>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MenuKind {
    Tasks,
    File,
    Downloads,
    View,
    Help,
}

#[derive(Debug, Clone)]
enum Message {
    TasksLoaded(Vec<DownloadTask>),
    UrlChanged(String),
    SaveDirChanged(String),
    ToggleAddBar,
    AddDownload,
    ToggleAddTorrent,
    TorrentInputChanged(String),
    AddTorrent,
    TorrentEvent(cdm_core::TorrentEvent),
    TorrentFilesLoaded(Vec<(String, u64)>),
    IpcAddDownload(AddDownloadRequest),
    ResumeAll,
    StopSelected,
    DeleteSelected,
    DeleteCompleted,
    DeleteCompletedFiles,
    StartQueue,
    StopQueue,
    ToggleSidebar,
    ToggleGroup(StatusGroup),
    FilterColumn(Option<usize>),
    FilterTextChanged(String),
    ShowOptions,
    OptionsMessage(options::OptionsMessage),
    SchedulerMessage(scheduler::SchedulerMessage),
    Preview,
    PreviewMessage(preview::PreviewMessage),
    Tick,
    ClearFilter,
    SelectTask(Uuid),
    Pause(Uuid),
    Resume(Uuid),
    Remove(Uuid),
    StopAll,
    OpenFolder(PathBuf),
    SelectSidebar(SidebarItem),
    SelectSpeedLimit(SpeedLimitOption),
    EngineEvent(DownloadEvent),
    ActionFailed(String),
    ToggleMenu(MenuKind),
    ToggleAbout,
    Reload,
    Exit,
    Escape,
    RetryFailed,
    OpenFile(PathBuf),
    CopyUrl(String),
    Redownload(Uuid),
    VerifyChecksum(Uuid),
    VerifyChecksumResult(Uuid, Result<String, String>),
    SortColumn(usize),
    Clipboard(Option<String>),
    FileDropped(PathBuf),
    Ignore,
    InfoUrlChanged(String),
    InfoUrlSubmit,
    InfoFilenameChanged(String),
    InfoDirChanged(String),
    InfoCategoryChanged(FileCategory),
    InfoRememberToggled(bool),
    InfoDescriptionChanged(String),
    InfoMirrorsChanged(String),
    InfoPickFolder,
    InfoProbe(InfoProbeOutcome),
    InfoStart,
    InfoLater,
    InfoCancel,
    ToggleAutostart(bool),
    DeleteHistoryOnly,
    DeleteWithFile,
    DeleteCancel,
    CursorMoved(iced::Point),
    OpenContext(Option<Uuid>, iced::Point),
    ContextAction(ContextAction, Option<Uuid>),
    ModifiersChanged(iced::keyboard::Modifiers),
    ClipGrabToggle(usize),
    ClipGrabAddSelected,
    ClipGrabCancel,
    BulkPause,
    BulkResume,
    BulkRemove,
    ClearMultiSelect,
    RenameFilenameChanged(String),
    RenameDirChanged(String),
    RenamePickFolder,
    RenameConfirm,
    RenameCancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ContextAction {
    Details,
    OpenFile,
    OpenFolder,
    Pause,
    Resume,
    Redownload,
    CopyUrl,
    Remove,
    AddUrl,
    ClearFilter,
    Rename,
}

impl CdmApp {
    fn new() -> (Self, Task<Message>) {
        let state_path = default_state_path();
        let load_path = state_path.clone();
        let config = load_config_sync();
        // Session torrent dibuat sinkron di thread terpisah agar tidak butuh
        // async di konstruktor iced.
        let torrent_dir = PathBuf::from(
            config
                .save_dir
                .clone()
                .filter(|d| !d.trim().is_empty())
                .unwrap_or_else(default_download_dir),
        );
        let torrents_slot = std::thread::scope(|sc| {
            sc.spawn(|| {
                tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .ok()
                    .and_then(|rt| rt.block_on(cdm_core::TorrentManager::new(torrent_dir)).ok())
            })
            .join()
            .ok()
            .flatten()
        });
        let torrents_arc = torrents_slot.expect("session torrent");

        // Default aktif: daftarkan CDM ke Run Windows supaya langsung terhubung setelah login.
        let autostart = config.autostart.unwrap_or(true);
        let _ = autostart::set_enabled(autostart);
        // Native messaging host didaftarkan sendiri saat startup (ID ekstensi tetap).
        let _ = nmhost_reg::ensure_registered();
        let engine_config = EngineConfig {
            max_concurrent_downloads: config.max_concurrent.unwrap_or(3).max(1),
            speed_limit_bps: config.speed_limit_bps,
            site_rules: config.site_rules.clone(),
        };
        // Proxy dari config dipakai sebelum client HTTP pertama dibangun.
        let proxy_mode = match options::ProxyChoice::from_key(config.proxy_mode.as_deref()) {
            options::ProxyChoice::System => cdm_core::proxy::ProxyMode::System,
            options::ProxyChoice::Direct => cdm_core::proxy::ProxyMode::Direct,
            options::ProxyChoice::Manual => cdm_core::proxy::ProxyMode::Manual {
                url: config.proxy_url.clone().unwrap_or_default(),
                bypass: config.proxy_bypass.clone().unwrap_or_default(),
            },
        };
        cdm_core::proxy::set(proxy_mode);
        let initial_speed_limit = SpeedLimitOption::from_bps(config.speed_limit_bps);
        (
            Self {
                manager: Arc::new(DownloadManager::new(engine_config)),
                torrents: torrents_arc,
                state_path,
                config: config.clone(),
                info: None,
                delete_confirm: None,
                tasks: Vec::new(),
                selected: SidebarItem { group: StatusGroup::All, cat: FileCategory::All },
                speed_limit: initial_speed_limit,
                url_input: String::new(),
                save_dir_input: config
                    .save_dir
                    .filter(|d| !d.trim().is_empty())
                    .unwrap_or_else(default_download_dir),
                show_add_bar: false,
                show_add_torrent: false,
                torrent_input: String::new(),
                error_banner: None,
                open_menu: None,
                show_about: false,
                autostart,
                options: options::OptionsState::default(),
                scheduler: scheduler::SchedulerState::default(),
                preview: preview::PreviewState::default(),
                filter_column: None,
                filter_text: String::new(),
                selected_task: None,
                collapsed: false,
                expanded: StatusGroup::ALL.iter().copied().collect(),
                queue_running: true,
                status_message: None,
                sort: config.sort,
                last_clipboard: None,
                clip_ticks: 0,
                cursor: iced::Point::new(0.0, 0.0),
                context_menu: None,
                multi_select: std::collections::HashSet::new(),
                select_anchor: None,
                modifiers: iced::keyboard::Modifiers::default(),
                clip_grab: None,
                rename: None,
            },
            Task::perform(
                async move { load_tasks(&load_path).await.unwrap_or_default() },
                Message::TasksLoaded,
            ),
        )
    }

    /// Buka dialog "Download File Info" dan langsung probe URL-nya.
    fn open_info_dialog(&mut self, url: String, custom_filename: Option<String>) -> Task<Message> {
        self.open_info_dialog_full(url, custom_filename, None, None, None)
    }

    fn open_info_dialog_full(
        &mut self,
        url: String,
        custom_filename: Option<String>,
        itag: Option<u32>,
        user_agent: Option<String>,
        referrer: Option<String>,
    ) -> Task<Message> {
        let filename_touched = custom_filename.is_some();
        let filename = custom_filename
            .map(|f| sanitize_filename(&f))
            .filter(|f| !f.is_empty())
            .unwrap_or_else(|| infer_filename_from_url(&url));
        let save_dir = self.save_dir_input.trim().to_string();
        let free = disk::free_bytes(&save_dir);
        self.info = Some(InfoDialog {
            url: url.clone(),
            filename,
            save_dir,
            category: FileCategory::Other,
            remember: true,
            description: String::new(),
            size: None,
            supports_range: false,
            free_bytes: free,
            probing: true,
            error: None,
            probed_url: String::new(),
            etag: None,
            last_modified: None,
            server_checksum: None,
            mirrors: String::new(),
            filename_touched,
            pending_start: false,
            itag,
            user_agent,
            referrer,
        });
        self.start_info_probe(url)
    }

    fn start_info_probe(&mut self, url: String) -> Task<Message> {
        if let Some(d) = self.info.as_mut() {
            d.probing = true;
            d.error = None;
        }
        let probe_url = url.clone();
        let itag = self.info.as_ref().and_then(|d| d.itag);
        let user_agent = self.info.as_ref().and_then(|d| d.user_agent.clone());
        let referrer = self.info.as_ref().and_then(|d| d.referrer.clone());
        Task::perform(
            async move {
                let client = cdm_core::proxy::apply(
                    reqwest::Client::builder().timeout(std::time::Duration::from_secs(20)),
                )
                .build()
                .map_err(|e| e.to_string())?;
                let res = if cdm_core::youtube::is_youtube_url(&probe_url) {
                    match cdm_core::youtube::resolve(&client, &probe_url, itag).await {
                        Ok(v) => cdm_core::probe::probe_url(
                            &client,
                            &v.url,
                            user_agent.as_deref(),
                            referrer.as_deref(),
                        )
                        .await
                        .map(|mut p| {
                            p.filename = v.filename;
                            p
                        })
                        .map_err(|e| e.to_string()),
                        Err(e) => Err(e.to_string()),
                    }
                } else {
                    cdm_core::probe::probe_url(
                        &client,
                        &probe_url,
                        user_agent.as_deref(),
                        referrer.as_deref(),
                    )
                    .await
                    .map_err(|e| e.to_string())
                };
                Ok::<InfoProbeOutcome, String>(InfoProbeOutcome { url: probe_url, result: res })
            },
            |res| match res {
                Ok(outcome) => Message::InfoProbe(outcome),
                Err(err) => Message::InfoProbe(InfoProbeOutcome {
                    url: String::new(),
                    result: Err(err),
                }),
            },
        )
    }

    fn enqueue_download_to(
        &mut self,
        url: String,
        custom_filename: Option<String>,
        save_dir: String,
        description: Option<String>,
        itag: Option<u32>,
        user_agent: Option<String>,
        referrer: Option<String>,
        mirrors: Vec<String>,
    ) -> Task<Message> {
        let filename = custom_filename
            .map(|f| sanitize_filename(&f))
            .filter(|f| !f.is_empty())
            .unwrap_or_else(|| infer_filename_from_url(&url));
        let dest = PathBuf::from(save_dir.trim()).join(&filename);
        let mut task = DownloadTask::new(url.clone(), filename, dest);
        task.save_dir = Some(save_dir.clone());
        task.description = description;
        task.itag = itag;
        task.user_agent = user_agent;
        task.referrer = referrer;
        task.mirrors = mirrors;

        // Cegah entri ganda untuk URL yang masih aktif/antre.
        if let Some(existing) = self.tasks.iter().find(|i| {
            i.task.url == url
                && i.task.itag == itag
                && !matches!(i.task.status, DownloadStatus::Completed)
        }) {
            let id = existing.task.id;
            let name = existing.task.filename.clone();
            self.selected_task = Some(id);
            self.error_banner = Some(format!("Sudah ada di daftar: {name}"));
            return Task::none();
        }

        if cdm_core::torrent::is_torrent_source(&url) {
            let id = task.id;
            task.status = DownloadStatus::Queued;
            self.tasks.insert(0, DownloadItem {
                task: task.clone(),
                speed_bps: 0,
                is_torrent: true,
                upload_bps: 0,
                peers: 0,
            });
            let torrents = Arc::clone(&self.torrents);
            let start = Task::perform(
                async move {
                    torrents
                        .add(id, cdm_core::TorrentSource::Magnet(url), Some(save_dir))
                        .await
                        .map(|_| ())
                        .map_err(|e| e.to_string())
                },
                |res| match res {
                    Ok(()) => Message::ActionFailed(String::new()),
                    Err(err) => Message::ActionFailed(err),
                },
            );
            return Task::batch([start, self.persist_tasks()]);
        }

        self.tasks.insert(0, DownloadItem { task: task.clone(), speed_bps: 0, is_torrent: false, upload_bps: 0, peers: 0 });

        // Saat antrean dihentikan, biarkan task berstatus Queued; on_tick yang memulai.
        if !self.queue_running {
            return self.persist_tasks();
        }

        let manager = Arc::clone(&self.manager);
        let start = Task::perform(
            async move { manager.start(task).await.map_err(|e| e.to_string()) },
            |res| match res {
                Ok(()) => Message::ActionFailed(String::new()),
                Err(err) => Message::ActionFailed(err),
            },
        );
        Task::batch([start, self.persist_tasks()])
    }

    /// "Download Later": masukkan ke daftar dengan status Queued tanpa mulai.
    fn enqueue_download_to_queued(
        &mut self,
        url: String,
        custom_filename: Option<String>,
        save_dir: String,
        description: Option<String>,
        itag: Option<u32>,
        user_agent: Option<String>,
        referrer: Option<String>,
        mirrors: Vec<String>,
    ) -> Task<Message> {
        let filename = custom_filename
            .map(|f| sanitize_filename(&f))
            .filter(|f| !f.is_empty())
            .unwrap_or_else(|| infer_filename_from_url(&url));
        let dest = PathBuf::from(save_dir.trim()).join(&filename);
        let mut task = DownloadTask::new(url, filename, dest);
        task.save_dir = Some(save_dir);
        task.description = description;
        task.itag = itag;
        task.user_agent = user_agent;
        task.referrer = referrer;
        task.mirrors = mirrors;
        task.status = DownloadStatus::Queued;
        self.tasks.insert(0, DownloadItem { task, speed_bps: 0, is_torrent: false, upload_bps: 0, peers: 0 });
        self.persist_tasks()
    }

    fn persist_tasks(&self) -> Task<Message> {
        let path = self.state_path.clone();
        let snapshot: Vec<DownloadTask> = self.tasks.iter().map(|i| {
            let mut t = i.task.clone();
            t.is_torrent = i.is_torrent;
            t
        }).collect();
        Task::perform(
            async move { save_tasks(&path, &snapshot).await.map_err(|e| e.to_string()) },
            |res| match res {
                Ok(()) => Message::ActionFailed(String::new()),
                Err(err) => Message::ActionFailed(err),
            },
        )
    }

    fn subscription(&self) -> Subscription<Message> {
        let manager = Arc::clone(&self.manager);
        let engine_sub = Subscription::run_with_id(
            "cdm-engine-events",
            iced::stream::channel(128, move |mut output| async move {
                let mut rx = manager.subscribe();
                while let Ok(event) = rx.recv().await {
                    if output.send(Message::EngineEvent(event)).await.is_err() { break; }
                }
            }),
        );
        let ipc_sub = Subscription::run_with_id(
            "cdm-ipc-server",
            iced::stream::channel(32, |mut output| async move {
                let (tx, mut rx) = mpsc::channel(32);
                tokio::spawn(ipc::run_ipc_server(tx));
                use iced::futures::StreamExt;
                while let Some(req) = rx.next().await {
                    if output.send(Message::IpcAddDownload(req)).await.is_err() { break; }
                }
            }),
        );
        let torrents = Arc::clone(&self.torrents);
        let torrent_sub = Subscription::run_with_id(
            "cdm-torrent-events",
            iced::stream::channel(128, move |mut output| async move {
                let mut rx = torrents.subscribe();
                while let Ok(event) = rx.recv().await {
                    if output.send(Message::TorrentEvent(event)).await.is_err() { break; }
                }
            }),
        );
        let tick_sub = Subscription::run_with_id(
            "cdm-clock",
            iced::stream::channel(8, |mut output| async move {
                let mut interval = tokio::time::interval(std::time::Duration::from_secs(1));
                loop {
                    interval.tick().await;
                    if output.send(Message::Tick).await.is_err() { break; }
                }
            }),
        );
        let keys = iced::keyboard::on_key_press(|key, mods| {
            if mods.control() {
                match key {
                    iced::keyboard::Key::Character(c) if c.eq_ignore_ascii_case("n") => {
                        Some(Message::ToggleAddBar)
                    }
                    iced::keyboard::Key::Character(c) if c.eq_ignore_ascii_case("q") => {
                        Some(Message::Exit)
                    }
                    _ => None,
                }
            } else {
                match key {
                    iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape) => {
                        Some(Message::Escape)
                    }
                    iced::keyboard::Key::Named(iced::keyboard::key::Named::F5) => {
                        Some(Message::Reload)
                    }
                    _ => None,
                }
            }
        });
        let window_events = iced::window::events().map(|(_id, ev)| match ev {
            iced::window::Event::FileDropped(path) => Message::FileDropped(path),
            _ => Message::Ignore,
        });
        let mouse_events = iced::event::listen_with(|event, _status, _window| match event {
            iced::Event::Mouse(iced::mouse::Event::CursorMoved { position, .. }) => {
                Some(Message::CursorMoved(position))
            }
            iced::Event::Keyboard(iced::keyboard::Event::ModifiersChanged(mods)) => {
                Some(Message::ModifiersChanged(mods))
            }
            _ => None,
        });
        Subscription::batch([engine_sub, ipc_sub, torrent_sub, tick_sub, keys, window_events, mouse_events])
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        if !matches!(message, Message::ToggleMenu(_)) {
            self.open_menu = None;
        }
        match message {
            Message::ToggleMenu(kind) => {
                self.open_menu = if self.open_menu == Some(kind) { None } else { Some(kind) };
                Task::none()
            }
            Message::ToggleAbout => { self.show_about = !self.show_about; Task::none() }
            Message::ToggleAutostart(on) => {
                self.autostart = on;
                self.config.autostart = Some(on);
                save_config_sync(&self.config);
                if let Err(err) = autostart::set_enabled(on) {
                    self.error_banner = Some(format!("Gagal mengatur autostart: {err}"));
                }
                Task::none()
            }
            Message::Reload => {
                let path = self.state_path.clone();
                Task::perform(
                    async move { load_tasks(&path).await.unwrap_or_default() },
                    Message::TasksLoaded,
                )
            }
            Message::Exit => iced::exit(),
            Message::Escape => {
                if self.rename.is_some() {
                    self.rename = None;
                } else if self.clip_grab.is_some() {
                    self.clip_grab = None;
                } else if self.context_menu.is_some() {
                    self.context_menu = None;
                } else if self.open_menu.is_some() {
                    self.open_menu = None;
                } else if self.delete_confirm.is_some() {
                    self.delete_confirm = None;
                } else if self.show_about {
                    self.show_about = false;
                } else if self.info.as_ref().map(|d| !d.probing).unwrap_or(false) {
                    self.info = None;
                }
                Task::none()
            }
            Message::RetryFailed => {
                let mut tasks_to_start = Vec::new();
                for item in self.tasks.iter_mut() {
                    if !item.is_torrent && matches!(item.task.status, DownloadStatus::Failed(_)) {
                        item.task.status = DownloadStatus::Queued;
                        item.speed_bps = 0;
                        tasks_to_start.push(item.task.clone());
                    }
                }
                if tasks_to_start.is_empty() {
                    return Task::none();
                }
                self.error_banner = None;
                if !self.queue_running {
                    return self.persist_tasks();
                }
                let manager = Arc::clone(&self.manager);
                let start = Task::perform(
                    async move {
                        for task in tasks_to_start {
                            let _ = manager.start(task).await;
                        }
                    },
                    |_| Message::ActionFailed(String::new()),
                );
                Task::batch([start, self.persist_tasks()])
            }
            Message::VerifyChecksum(id) => {
                let Some(item) = self.tasks.iter().find(|i| i.task.id == id) else {
                    return Task::none();
                };
                let path = item.task.destination.clone();
                self.status_message =
                    Some(("Menghitung SHA-256...".into(), std::time::Instant::now()));
                Task::perform(
                    async move {
                        cdm_core::checksum::sha256_file(&path)
                            .await
                            .map_err(|e| e.to_string())
                    },
                    move |res| Message::VerifyChecksumResult(id, res),
                )
            }
            Message::VerifyChecksumResult(id, res) => {
                let name = self
                    .tasks
                    .iter()
                    .find(|i| i.task.id == id)
                    .map(|i| i.task.filename.clone())
                    .unwrap_or_default();
                match res {
                    Ok(hash) => {
                        self.status_message = Some((
                            format!("SHA-256 {name}: {hash}"),
                            std::time::Instant::now(),
                        ));
                    }
                    Err(err) => {
                        self.error_banner = Some(format!("Gagal verifikasi checksum: {err}"));
                    }
                }
                Task::none()
            }
            Message::SortColumn(idx) => {
                self.sort = match self.sort {
                    None => Some((idx, true)),
                    Some((c, true)) if c == idx => Some((idx, false)),
                    Some((c, false)) if c == idx => None,
                    Some(_) => Some((idx, true)),
                };
                self.config.sort = self.sort;
                save_config_sync(&self.config);
                Task::none()
            }
            Message::Clipboard(text) => {
                let Some(text) = text else {
                    return Task::none();
                };
                if self.last_clipboard.as_deref() == Some(text.as_str()) {
                    return Task::none();
                }
                self.last_clipboard = Some(text.clone());
                if self.config.clipboard_watch.unwrap_or(true)
                    && self.info.is_none()
                    && self.clip_grab.is_none()
                {
                    let urls = find_all_urls(&text);
                    if urls.len() > 1 {
                        self.status_message = Some((
                            format!("{} URL terdeteksi di clipboard", urls.len()),
                            std::time::Instant::now(),
                        ));
                        self.clip_grab = Some(ClipGrab {
                            urls: urls.into_iter().map(|u| (u, true)).collect(),
                        });
                        return Task::none();
                    }
                    if let Some(url) = urls.into_iter().next() {
                        self.status_message = Some((
                            "URL terdeteksi di clipboard".into(),
                            std::time::Instant::now(),
                        ));
                        return self.open_info_dialog(url, None);
                    }
                }
                Task::none()
            }
            Message::ModifiersChanged(mods) => {
                self.modifiers = mods;
                Task::none()
            }
            Message::ClipGrabToggle(idx) => {
                if let Some(g) = self.clip_grab.as_mut() {
                    if let Some((_, checked)) = g.urls.get_mut(idx) {
                        *checked = !*checked;
                    }
                }
                Task::none()
            }
            Message::ClipGrabCancel => {
                self.clip_grab = None;
                Task::none()
            }
            Message::ClipGrabAddSelected => {
                let Some(g) = self.clip_grab.take() else {
                    return Task::none();
                };
                let save_dir = self.save_dir_input.trim().to_string();
                let chosen: Vec<String> = g
                    .urls
                    .into_iter()
                    .filter_map(|(u, checked)| if checked { Some(u) } else { None })
                    .collect();
                if chosen.is_empty() {
                    return Task::none();
                }
                let count = chosen.len();
                let mut tasks = Vec::new();
                for url in chosen {
                    tasks.push(self.enqueue_download_to(
                        url,
                        None,
                        save_dir.clone(),
                        None,
                        None,
                        None,
                        None,
                        Vec::new(),
                    ));
                }
                self.status_message = Some((
                    format!("{count} URL ditambahkan dari clipboard"),
                    std::time::Instant::now(),
                ));
                Task::batch(tasks)
            }
            Message::FileDropped(path) => {
                let ext = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.to_lowercase())
                    .unwrap_or_default();
                if ext == "torrent" {
                    let name = path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "torrent.bin".into());
                    let save_dir = self.save_dir_input.trim().to_string();
                    let dest = PathBuf::from(&save_dir).join(&name);
                    let mut task = DownloadTask::new(format!("file://{}", path.display()), name, dest);
                    task.save_dir = Some(save_dir.clone());
                    task.is_torrent = true;
                    task.status = DownloadStatus::Queued;
                    let id = task.id;
                    self.tasks.insert(0, DownloadItem {
                        task,
                        speed_bps: 0,
                        is_torrent: true,
                        upload_bps: 0,
                        peers: 0,
                    });
                    let torrents = Arc::clone(&self.torrents);
                    let start = Task::perform(
                        async move {
                            let bytes = tokio::fs::read(&path).await.map_err(|e| e.to_string())?;
                            torrents
                                .add(id, cdm_core::TorrentSource::TorrentBytes(bytes), Some(save_dir))
                                .await
                                .map(|_| ())
                                .map_err(|e| e.to_string())
                        },
                        |res| match res {
                            Ok(()) => Message::ActionFailed(String::new()),
                            Err(err) => Message::ActionFailed(format!("Torrent gagal: {err}")),
                        },
                    );
                    return Task::batch([start, self.persist_tasks()]);
                }
                if ext == "txt" || ext == "url" {
                    let path = path.clone();
                    let task = async move {
                        tokio::fs::read_to_string(&path)
                            .await
                            .ok()
                            .and_then(|s| find_first_url(&s))
                            .ok_or_else(|| "Tidak ada URL di file itu".to_string())
                    };
                    return Task::perform(task, |res| match res {
                        Ok(url) => Message::IpcAddDownload(cdm_ipc::AddDownloadRequest {
                            url,
                            filename: None,
                            referrer: None,
                            user_agent: None,
                            itag: None,
                        }),
                        Err(err) => Message::ActionFailed(err),
                    });
                }
                self.error_banner = Some(format!(
                    "File {} tidak dikenali (dukung: .torrent, .txt, .url)",
                    path.display()
                ));
                Task::none()
            }
            Message::Ignore => Task::none(),
            Message::OpenFile(path) => {
                #[cfg(target_os = "windows")]
                let spawned = std::process::Command::new("cmd")
                    .args(["/C", "start", ""])
                    .arg(&path)
                    .spawn();
                #[cfg(target_os = "macos")]
                let spawned = std::process::Command::new("open").arg(&path).spawn();
                #[cfg(all(unix, not(target_os = "macos")))]
                let spawned = std::process::Command::new("xdg-open").arg(&path).spawn();
                if let Err(err) = spawned {
                    self.error_banner = Some(format!("Gagal membuka file: {err}"));
                }
                Task::none()
            }
            Message::CopyUrl(url) => {
                self.status_message = Some(("URL disalin ke clipboard".into(), std::time::Instant::now()));
                self.last_clipboard = Some(url.clone());
                iced::clipboard::write(url)
            }
            Message::Redownload(id) => {
                let Some(item) = self.tasks.iter_mut().find(|i| i.task.id == id) else {
                    return Task::none();
                };
                if item.is_torrent {
                    return Task::none();
                }
                item.task.downloaded_bytes = 0;
                item.task.segments.clear();
                item.task.status = DownloadStatus::Queued;
                item.task.etag = None;
                item.task.last_modified = None;
                item.speed_bps = 0;
                let task = item.task.clone();
                let dest = task.destination.clone();
                let manager = Arc::clone(&self.manager);
                self.status_message = Some((
                    format!("Mengunduh ulang: {}", task.filename),
                    std::time::Instant::now(),
                ));
                let start = Task::perform(
                    async move {
                        let _ = tokio::fs::remove_file(&dest).await;
                        manager.start(task).await.map_err(|e| e.to_string())
                    },
                    |res| match res {
                        Ok(()) => Message::ActionFailed(String::new()),
                        Err(err) => Message::ActionFailed(err),
                    },
                );
                Task::batch([start, self.persist_tasks()])
            }
            Message::TasksLoaded(loaded) => {
                self.tasks = loaded
                    .into_iter()
                    .map(|task| DownloadItem {
                        is_torrent: task.is_torrent,
                        task,
                        speed_bps: 0,
                        upload_bps: 0,
                        peers: 0,
                    })
                    .collect();
                Task::none()
            }
            Message::UrlChanged(v) => { self.url_input = v; Task::none() }
            Message::SaveDirChanged(v) => {
                self.save_dir_input = v;
                self.config.save_dir = Some(self.save_dir_input.clone());
                save_config_sync(&self.config);
                Task::none()
            }
            Message::ToggleAddBar => { self.show_add_bar = !self.show_add_bar; Task::none() }
            Message::SelectSidebar(item) => { self.selected = item; Task::none() }
            Message::SelectSpeedLimit(limit) => {
                self.speed_limit = limit;
                self.manager.set_speed_limit(limit.as_bps());
                self.config.speed_limit_bps = limit.as_bps();
                save_config_sync(&self.config);
                Task::none()
            }
            Message::AddDownload => {
                let url = self.url_input.trim().to_string();
                if url.is_empty() {
                    self.error_banner = Some("URL tidak boleh kosong.".into());
                    return Task::none();
                }
                self.error_banner = None;
                self.url_input.clear();
                self.show_add_bar = false;
                self.open_info_dialog(url, None)
            }
            Message::IpcAddDownload(req) => {
                self.error_banner = None;
                if cdm_core::torrent::is_torrent_source(&req.url) {
                    self.torrent_input = req.url;
                    return self.update(Message::AddTorrent);
                }
                self.open_info_dialog_full(req.url, req.filename, req.itag, req.user_agent, req.referrer)
            }
            Message::ToggleAddTorrent => {
                self.show_add_torrent = !self.show_add_torrent;
                if self.show_add_torrent { self.show_add_bar = false; }
                Task::none()
            }
            Message::TorrentInputChanged(v) => { self.torrent_input = v; Task::none() }
            Message::AddTorrent => {
                let url = self.torrent_input.trim().to_string();
                if url.is_empty() {
                    self.error_banner = Some("Magnet / URL torrent tidak boleh kosong.".into());
                    return Task::none();
                }
                if !cdm_core::torrent::is_torrent_source(&url) {
                    self.error_banner = Some("Itu bukan magnet link atau URL .torrent.".into());
                    return Task::none();
                }
                self.error_banner = None;
                self.torrent_input.clear();
                self.show_add_torrent = false;
                let save_dir = self.save_dir_input.trim().to_string();
                let name = infer_filename_from_url(&url);
                let filename = if name.is_empty() { "torrent".to_string() } else { name };
                let dest = PathBuf::from(&save_dir).join(&filename);
                let mut task = DownloadTask::new(url.clone(), filename, dest);
                task.save_dir = Some(save_dir.clone());
                task.is_torrent = true;
                task.status = DownloadStatus::Queued;
                let id = task.id;
                self.tasks.insert(0, DownloadItem {
                    task,
                    speed_bps: 0,
                    is_torrent: true,
                    upload_bps: 0,
                    peers: 0,
                });
                let torrents = Arc::clone(&self.torrents);
                let start = Task::perform(
                    async move {
                        torrents
                            .add(id, cdm_core::TorrentSource::Magnet(url), Some(save_dir))
                            .await
                            .map(|_| ())
                            .map_err(|e| e.to_string())
                    },
                    |res| match res {
                        Ok(()) => Message::ActionFailed(String::new()),
                        Err(err) => Message::ActionFailed(format!("Torrent gagal: {err}")),
                    },
                );
                Task::batch([start, self.persist_tasks()])
            }
            Message::TorrentEvent(event) => self.handle_torrent_event(event),
            Message::TorrentFilesLoaded(files) => {
                for (name, len) in files {
                    self.preview.items.push(preview::PreviewItem {
                        name,
                        size: Some(len),
                        kind: "Torrent".into(),
                    });
                }
                Task::none()
            }
            Message::ResumeAll => {
                let ids: Vec<Uuid> = self
                    .tasks
                    .iter()
                    .filter(|i| !i.is_torrent && matches!(i.task.status, DownloadStatus::Paused | DownloadStatus::Failed(_) | DownloadStatus::Queued))
                    .map(|i| i.task.id)
                    .collect();
                let mut tasks_to_start = Vec::new();
                for id in ids {
                    if let Some(item) = self.tasks.iter_mut().find(|i| i.task.id == id) {
                        item.task.status = DownloadStatus::Queued;
                        tasks_to_start.push(item.task.clone());
                    }
                }
                let manager = Arc::clone(&self.manager);
                let start = Task::perform(
                    async move {
                        for task in tasks_to_start {
                            let _ = manager.start(task).await;
                        }
                        Ok::<(), String>(())
                    },
                    |res| match res {
                        Ok(()) => Message::ActionFailed(String::new()),
                        Err(err) => Message::ActionFailed(err),
                    },
                );
                Task::batch([start, self.persist_tasks()])
            }
            Message::StopSelected => {
                let ids: Vec<Uuid> = self
                    .tasks
                    .iter()
                    .filter(|i| !i.is_torrent && matches!(i.task.status, DownloadStatus::Downloading | DownloadStatus::Probing))
                    .map(|i| i.task.id)
                    .collect();
                let manager = Arc::clone(&self.manager);
                Task::perform(
                    async move {
                        for id in ids {
                            let _ = manager.pause(id).await;
                        }
                        Ok::<(), String>(())
                    },
                    |_| Message::ActionFailed(String::new()),
                )
            }
            Message::DeleteSelected => {
                let mut ids: Vec<Uuid> = self.multi_select.iter().copied().collect();
                if ids.is_empty() {
                    if let Some(id) = self.selected_task.or_else(|| {
                        self.tasks
                            .iter()
                            .find(|i| self.selected.matches_task(&i.task, i.is_torrent))
                            .map(|i| i.task.id)
                    }) {
                        ids.push(id);
                    }
                }
                if ids.is_empty() {
                    return Task::none();
                }
                if ids.len() == 1 {
                    return self.update(Message::Remove(ids[0]));
                }
                let items: Vec<&DownloadItem> = self
                    .tasks
                    .iter()
                    .filter(|i| ids.contains(&i.task.id))
                    .collect();
                if items.is_empty() {
                    return Task::none();
                }
                let names: Vec<String> = items
                    .iter()
                    .take(2)
                    .map(|i| i.task.filename.clone())
                    .collect();
                let has_file = items
                    .iter()
                    .any(|i| i.task.destination.exists() || i.task.part_path().exists());
                self.delete_confirm = Some(DeleteConfirm {
                    name: format!("{} item terpilih ({})", ids.len(), names.join(", ")),
                    ids,
                    path: PathBuf::new(),
                    has_file,
                });
                Task::none()
            }
            Message::DeleteCompleted => {
                let completed: Vec<(Uuid, String, PathBuf)> = self
                    .tasks
                    .iter()
                    .filter(|i| matches!(i.task.status, DownloadStatus::Completed))
                    .map(|i| (i.task.id, i.task.filename.clone(), i.task.destination.clone()))
                    .collect();
                if completed.is_empty() {
                    return Task::none();
                }
                let count = completed.len();
                let ids: Vec<Uuid> = completed.iter().map(|(id, _, _)| *id).collect();
                self.delete_confirm = Some(DeleteConfirm {
                    ids,
                    name: format!("{count} file selesai"),
                    path: PathBuf::new(),
                    has_file: completed.iter().any(|(_, _, p)| p.exists()),
                });
                Task::none()
            }
            Message::DeleteCompletedFiles => {
                let missing: Vec<Uuid> = self
                    .tasks
                    .iter()
                    .filter(|i| {
                        matches!(i.task.status, DownloadStatus::Completed)
                            && !i.task.destination.exists()
                    })
                    .map(|i| i.task.id)
                    .collect();
                if missing.is_empty() {
                    self.error_banner = Some("Tidak ada file yang hilang dari disk.".into());
                    return Task::none();
                }
                self.tasks.retain(|i| !missing.contains(&i.task.id));
                if let Some(sel) = self.selected_task {
                    if missing.contains(&sel) {
                        self.selected_task = None;
                    }
                }
                self.persist_tasks()
            }
            Message::StartQueue => { self.queue_running = true; Task::none() }
            Message::StopQueue => { self.queue_running = false; Task::none() }
            Message::ToggleSidebar => {
                self.collapsed = !self.collapsed;
                Task::none()
            }
            Message::ToggleGroup(g) => {
                if !self.expanded.remove(&g) {
                    self.expanded.insert(g);
                }
                Task::none()
            }
            Message::FilterColumn(idx) => {
                self.filter_column = if self.filter_column == idx { None } else { idx };
                Task::none()
            }
            Message::FilterTextChanged(v) => { self.filter_text = v; Task::none() }
            Message::ClearFilter => {
                self.filter_column = None;
                self.filter_text.clear();
                Task::none()
            }
            Message::SelectTask(id) => {
                self.context_menu = None;
                if self.modifiers.control() {
                    if !self.multi_select.remove(&id) {
                        self.multi_select.insert(id);
                    }
                    self.select_anchor = Some(id);
                    self.selected_task = Some(id);
                } else if self.modifiers.shift() {
                    let anchor = self.select_anchor.or(self.selected_task);
                    let ids: Vec<Uuid> = self.tasks.iter().map(|i| i.task.id).collect();
                    if let Some(a) = anchor {
                        if let (Some(ai), Some(bi)) =
                            (ids.iter().position(|x| *x == a), ids.iter().position(|x| *x == id))
                        {
                            let (lo, hi) = if ai <= bi { (ai, bi) } else { (bi, ai) };
                            for x in &ids[lo..=hi] {
                                self.multi_select.insert(*x);
                            }
                        }
                    } else {
                        self.multi_select.insert(id);
                        self.select_anchor = Some(id);
                    }
                    self.selected_task = Some(id);
                } else {
                    self.multi_select.clear();
                    self.select_anchor = Some(id);
                    self.selected_task = if self.selected_task == Some(id) {
                        None
                    } else {
                        Some(id)
                    };
                }
                Task::none()
            }
            Message::ClearMultiSelect => {
                self.multi_select.clear();
                self.select_anchor = None;
                Task::none()
            }
            Message::BulkPause => {
                let ids: Vec<Uuid> = self.multi_select.iter().copied().collect();
                if ids.is_empty() {
                    return Task::none();
                }
                let torrent_ids: Vec<Uuid> = self
                    .tasks
                    .iter()
                    .filter(|i| i.is_torrent && ids.contains(&i.task.id))
                    .map(|i| i.task.id)
                    .collect();
                let manager = Arc::clone(&self.manager);
                let torrents = Arc::clone(&self.torrents);
                Task::perform(
                    async move {
                        for id in ids {
                            if torrent_ids.contains(&id) {
                                let _ = torrents.pause(id).await;
                            } else {
                                let _ = manager.pause(id).await;
                            }
                        }
                        Ok::<(), String>(())
                    },
                    |_| Message::ActionFailed(String::new()),
                )
            }
            Message::BulkResume => {
                let ids: Vec<Uuid> = self.multi_select.iter().copied().collect();
                if ids.is_empty() {
                    return Task::none();
                }
                let mut http_tasks: Vec<DownloadTask> = Vec::new();
                let mut torrent_ids: Vec<Uuid> = Vec::new();
                for item in self.tasks.iter_mut() {
                    if !ids.contains(&item.task.id) {
                        continue;
                    }
                    if item.is_torrent {
                        item.task.status = DownloadStatus::Queued;
                        torrent_ids.push(item.task.id);
                    } else if matches!(
                        item.task.status,
                        DownloadStatus::Paused | DownloadStatus::Failed(_) | DownloadStatus::Queued
                    ) {
                        item.task.status = DownloadStatus::Queued;
                        http_tasks.push(item.task.clone());
                    }
                }
                let manager = Arc::clone(&self.manager);
                let torrents = Arc::clone(&self.torrents);
                Task::perform(
                    async move {
                        for id in torrent_ids {
                            let _ = torrents.resume(id).await;
                        }
                        for task in http_tasks {
                            let _ = manager.start(task).await;
                        }
                        Ok::<(), String>(())
                    },
                    |_| Message::ActionFailed(String::new()),
                )
            }
            Message::BulkRemove => return self.update(Message::DeleteSelected),
            Message::RenameFilenameChanged(v) => {
                if let Some(r) = self.rename.as_mut() {
                    r.filename = v;
                }
                Task::none()
            }
            Message::RenameDirChanged(v) => {
                if let Some(r) = self.rename.as_mut() {
                    r.save_dir = v;
                }
                Task::none()
            }
            Message::RenamePickFolder => {
                let start = self.rename.as_ref().map(|r| r.save_dir.clone());
                if let Some(dir) = disk::pick_folder("Pilih folder tujuan", start.as_deref()) {
                    if let Some(r) = self.rename.as_mut() {
                        r.save_dir = dir;
                    }
                }
                Task::none()
            }
            Message::RenameCancel => {
                self.rename = None;
                Task::none()
            }
            Message::RenameConfirm => {
                let Some(r) = self.rename.take() else {
                    return Task::none();
                };
                let filename = sanitize_filename(&r.filename);
                let save_dir = r.save_dir.trim().to_string();
                if filename.is_empty() || save_dir.is_empty() {
                    self.error_banner = Some("Nama file dan folder tidak boleh kosong.".into());
                    self.rename = Some(r);
                    return Task::none();
                }
                let Some(pos) = self.tasks.iter().position(|i| i.task.id == r.id) else {
                    return Task::none();
                };
                if self.tasks[pos].is_torrent {
                    self.error_banner = Some("Rename/Move belum didukung untuk torrent.".into());
                    self.rename = Some(r);
                    return Task::none();
                }
                let status = self.tasks[pos].task.status.clone();
                if matches!(status, DownloadStatus::Downloading | DownloadStatus::Probing) {
                    self.error_banner = Some("Jeda dulu sebelum rename/move file yang sedang diunduh.".into());
                    self.rename = Some(r);
                    return Task::none();
                }
                let old_dest = self.tasks[pos].task.destination.clone();
                let old_part = self.tasks[pos].task.part_path();
                let new_dest = PathBuf::from(&save_dir).join(&filename);
                let mut new_part_os = new_dest.as_os_str().to_os_string();
                new_part_os.push(".cdmpart");
                let new_part = PathBuf::from(new_part_os);

                if status == DownloadStatus::Completed && old_dest != new_dest && old_dest.exists() {
                    if let Some(parent) = new_dest.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    let moved = std::fs::rename(&old_dest, &new_dest).or_else(|_| {
                        std::fs::copy(&old_dest, &new_dest).and_then(|_| std::fs::remove_file(&old_dest))
                    });
                    if let Err(e) = moved {
                        self.error_banner = Some(format!("Gagal memindahkan file: {e}"));
                        self.rename = Some(r);
                        return Task::none();
                    }
                } else if old_part != new_part && old_part.exists() {
                    if let Some(parent) = new_part.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    if let Err(e) = std::fs::rename(&old_part, &new_part) {
                        self.error_banner = Some(format!("Gagal memindahkan file sementara: {e}"));
                        self.rename = Some(r);
                        return Task::none();
                    }
                }
                let item = &mut self.tasks[pos];
                item.task.filename = filename;
                item.task.destination = new_dest;
                item.task.save_dir = Some(save_dir);
                self.status_message = Some((
                    format!("Disimpan: {}", item.task.filename),
                    std::time::Instant::now(),
                ));
                self.persist_tasks()
            }
            Message::CursorMoved(pos) => {
                self.cursor = pos;
                Task::none()
            }
            Message::OpenContext(target, pos) => {
                if let Some(id) = target {
                    self.selected_task = Some(id);
                }
                self.context_menu = Some((target, pos));
                Task::none()
            }
            Message::ContextAction(act, target) => {
                self.context_menu = None;
                match act {
                    ContextAction::AddUrl => return self.update(Message::ToggleAddBar),
                    ContextAction::ClearFilter => return self.update(Message::ClearFilter),
                    ContextAction::Details => {
                        if let Some(id) = target {
                            return self.update(Message::SelectTask(id));
                        }
                    }
                    ContextAction::OpenFile => {
                        if let Some(id) = target {
                            if let Some(t) = self.tasks.iter().find(|i| i.task.id == id) {
                                if t.task.status == DownloadStatus::Completed {
                                    let dest = t.task.destination.display().to_string();
                                    let _ = std::thread::spawn(move || {
                                        let _ = std::process::Command::new("cmd")
                                            .args(["/C", "start", "", &dest])
                                            .spawn();
                                    });
                                }
                            }
                        }
                    }
                    ContextAction::OpenFolder => {
                        if let Some(id) = target {
                            if let Some(t) = self.tasks.iter().find(|i| i.task.id == id) {
                                return self.update(Message::OpenFolder(t.task.destination.clone()));
                            }
                        }
                    }
                    ContextAction::Pause => {
                        if let Some(id) = target {
                            return self.update(Message::Pause(id));
                        }
                    }
                    ContextAction::Resume => {
                        if let Some(id) = target {
                            return self.update(Message::Resume(id));
                        }
                    }
                    ContextAction::Redownload => {
                        if let Some(id) = target {
                            return self.update(Message::Redownload(id));
                        }
                    }
                    ContextAction::CopyUrl => {
                        if let Some(id) = target {
                            if let Some(t) = self.tasks.iter().find(|i| i.task.id == id) {
                                return self.update(Message::CopyUrl(t.task.url.clone()));
                            }
                        }
                    }
                    ContextAction::Remove => {
                        if let Some(id) = target {
                            return self.update(Message::Remove(id));
                        }
                    }
                    ContextAction::Rename => {
                        if let Some(id) = target {
                            if let Some(t) = self.tasks.iter().find(|i| i.task.id == id) {
                                let save_dir = t
                                    .task
                                    .save_dir
                                    .clone()
                                    .filter(|d| !d.trim().is_empty())
                                    .or_else(|| {
                                        t.task
                                            .destination
                                            .parent()
                                            .map(|p| p.to_string_lossy().into_owned())
                                    })
                                    .unwrap_or_else(default_download_dir);
                                self.rename = Some(RenameDialog {
                                    id,
                                    filename: t.task.filename.clone(),
                                    save_dir,
                                });
                            }
                        }
                    }
                }
                Task::none()
            }
            Message::ShowOptions => {
                self.options.open = true;
                self.options.max_concurrent = self.config.max_concurrent.unwrap_or(3).to_string();
                self.options.speed_limit = self
                    .speed_limit
                    .as_bps()
                    .map(|b| (b / 1024).to_string())
                    .unwrap_or_else(|| "0".into());
                self.options.torrent_port = self.config.torrent_port.unwrap_or(0).to_string();
                self.options.confirm_delete = self.config.confirm_delete.unwrap_or(true);
                self.options.clipboard_watch = self.config.clipboard_watch.unwrap_or(true);
                self.options.proxy =
                    options::ProxyChoice::from_key(self.config.proxy_mode.as_deref());
                self.options.proxy_url = self.config.proxy_url.clone().unwrap_or_default();
                self.options.proxy_bypass = self.config.proxy_bypass.clone().unwrap_or_default();
                self.options.system_proxy_info = cdm_core::proxy::system_proxy_display()
                    .unwrap_or_else(|| "tidak ada (koneksi langsung)".into());
                self.options.category_dirs = self
                    .config
                    .category_dirs
                    .iter()
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect();
                self.options.site_rules = self
                    .config
                    .site_rules
                    .iter()
                    .map(|(host, rule)| {
                        (
                            host.clone(),
                            rule.user_agent.clone().unwrap_or_default(),
                            rule.referrer.clone().unwrap_or_default(),
                            rule.connections
                                .map(|c| c.to_string())
                                .unwrap_or_default(),
                        )
                    })
                    .collect();
                Task::none()
            }
            Message::OptionsMessage(msg) => self.handle_options_message(msg),
            Message::SchedulerMessage(msg) => self.handle_scheduler_message(msg),
            Message::Preview => self.open_preview(),
            Message::PreviewMessage(msg) => {
                if matches!(msg, preview::PreviewMessage::Close) {
                    self.preview.open = false;
                }
                Task::none()
            }
            Message::Tick => self.on_tick(),
            Message::InfoUrlChanged(v) => {
                if let Some(d) = self.info.as_mut() { d.url = v; d.filename_touched = false; }
                Task::none()
            }
            Message::InfoUrlSubmit => {
                let url = self.info.as_ref().map(|d| d.url.trim().to_string()).unwrap_or_default();
                if url.is_empty() {
                    if let Some(d) = self.info.as_mut() { d.error = Some("URL tidak boleh kosong.".into()); }
                    return Task::none();
                }
                self.start_info_probe(url)
            }
            Message::InfoFilenameChanged(v) => {
                if let Some(d) = self.info.as_mut() { d.filename = v; d.filename_touched = true; }
                Task::none()
            }
            Message::InfoDirChanged(v) => {
                if let Some(d) = self.info.as_mut() { d.save_dir = v; }
                Task::none()
            }
            Message::InfoCategoryChanged(cat) => {
                if let Some(d) = self.info.as_mut() {
                    d.category = cat;
                    let key = cat.label();
                    if let Some(dir) = self.config.category_dirs.get(key) {
                        d.save_dir = dir.clone();
                    }
                    d.free_bytes = disk::free_bytes(&d.save_dir);
                }
                Task::none()
            }
            Message::InfoRememberToggled(v) => {
                if let Some(d) = self.info.as_mut() { d.remember = v; }
                Task::none()
            }
            Message::InfoDescriptionChanged(v) => {
                if let Some(d) = self.info.as_mut() { d.description = v; }
                Task::none()
            }
            Message::InfoMirrorsChanged(v) => {
                if let Some(d) = self.info.as_mut() { d.mirrors = v; }
                Task::none()
            }
            Message::InfoPickFolder => {
                let start = self.info.as_ref().map(|d| d.save_dir.clone());
                let picked = disk::pick_folder("Pilih folder simpan", start.as_deref());
                if let (Some(dir), Some(d)) = (picked, self.info.as_mut()) {
                    d.save_dir = dir;
                    d.free_bytes = disk::free_bytes(&d.save_dir);
                }
                Task::none()
            }
            Message::InfoProbe(outcome) => {
                if let Some(d) = self.info.as_mut() {
                    if d.url.trim() != outcome.url { return Task::none(); }
                    d.probing = false;
                    match outcome.result {
                        Ok(probe) => {
                            d.error = None;
                            d.probed_url = probe.final_url;
                            d.size = probe.total_bytes;
                            d.supports_range = probe.supports_range;
                            d.etag = probe.etag;
                            d.last_modified = probe.last_modified;
                            d.server_checksum = probe.server_checksum;
                            d.user_agent = Some(probe.user_agent);
                            if !d.filename_touched && !probe.filename.is_empty() {
                                d.filename = probe.filename;
                            }
                        }
                        Err(err) => { d.error = Some(err); }
                    }
                }
                let resume = self
                    .info
                    .as_ref()
                    .map(|d| d.pending_start && !d.probing)
                    .unwrap_or(false);
                if resume {
                    if let Some(d) = self.info.as_mut() { d.pending_start = false; }
                    return self.update(Message::InfoStart);
                }
                Task::none()
            }
            Message::InfoStart => {
                let Some(d) = self.info.clone() else { return Task::none(); };
                if cdm_core::youtube::is_youtube_url(&d.url) && d.probed_url.trim().is_empty() {
                    if let Some(dd) = self.info.as_mut() { dd.pending_start = true; }
                    return self.start_info_probe(d.url.clone());
                }
                let url = if cdm_core::youtube::is_youtube_url(&d.url) || d.probed_url.trim().is_empty() {
                    d.url.trim().to_string()
                } else {
                    d.probed_url.clone()
                };
                if url.is_empty() {
                    if let Some(dd) = self.info.as_mut() { dd.error = Some("URL tidak boleh kosong.".into()); }
                    return Task::none();
                }
                let filename = sanitize_filename(&d.filename);
                let filename = if filename.is_empty() { infer_filename_from_url(&url) } else { filename };
                let save_dir = d.save_dir.trim().to_string();
                if save_dir.is_empty() {
                    if let Some(dd) = self.info.as_mut() { dd.error = Some("Folder simpan tidak boleh kosong.".into()); }
                    return Task::none();
                }
                self.config.save_dir = Some(save_dir.clone());
                if d.remember {
                    self.config.category_dirs.insert(d.category.label().to_string(), save_dir.clone());
                }
                save_config_sync(&self.config);
                self.save_dir_input = save_dir.clone();
                self.info = None;
                let desc = if d.description.trim().is_empty() { None } else { Some(d.description.trim().to_string()) };
                let mirrors: Vec<String> = d
                    .mirrors
                    .split_whitespace()
                    .filter(|u| u.starts_with("http://") || u.starts_with("https://"))
                    .map(str::to_string)
                    .collect();
                self.enqueue_download_to(
                    url,
                    Some(filename),
                    save_dir,
                    desc,
                    d.itag,
                    d.user_agent,
                    d.referrer,
                    mirrors,
                )
            }
            Message::InfoLater => {
                let Some(d) = self.info.clone() else { return Task::none(); };
                if cdm_core::youtube::is_youtube_url(&d.url) && d.probed_url.trim().is_empty() {
                    return self.start_info_probe(d.url.clone());
                }
                let url = if cdm_core::youtube::is_youtube_url(&d.url) || d.probed_url.trim().is_empty() {
                    d.url.trim().to_string()
                } else {
                    d.probed_url.clone()
                };
                if url.is_empty() { return Task::none(); }
                let filename = sanitize_filename(&d.filename);
                let filename = if filename.is_empty() { infer_filename_from_url(&url) } else { filename };
                let save_dir = d.save_dir.trim().to_string();
                self.info = None;
                let desc = if d.description.trim().is_empty() { None } else { Some(d.description.trim().to_string()) };
                let mirrors: Vec<String> = d
                    .mirrors
                    .split_whitespace()
                    .filter(|u| u.starts_with("http://") || u.starts_with("https://"))
                    .map(str::to_string)
                    .collect();
                self.enqueue_download_to_queued(
                    url,
                    Some(filename),
                    save_dir,
                    desc,
                    d.itag,
                    d.user_agent,
                    d.referrer,
                    mirrors,
                )
            }
            Message::InfoCancel => { self.info = None; Task::none() }
            Message::Pause(id) => {
                let is_torrent = self
                    .tasks
                    .iter()
                    .find(|i| i.task.id == id)
                    .map(|i| i.is_torrent)
                    .unwrap_or(false);
                if is_torrent {
                    let torrents = Arc::clone(&self.torrents);
                    return Task::perform(
                        async move { torrents.pause(id).await.map_err(|e| e.to_string()) },
                        |res| match res {
                            Ok(()) => Message::ActionFailed(String::new()),
                            Err(e) => Message::ActionFailed(e),
                        },
                    );
                }
                let manager = Arc::clone(&self.manager);
                Task::perform(
                    async move { manager.pause(id).await.map_err(|e| e.to_string()) },
                    |res| match res { Ok(()) => Message::ActionFailed(String::new()), Err(e) => Message::ActionFailed(e) },
                )
            }
            Message::Resume(id) => {
                let is_torrent = self
                    .tasks
                    .iter()
                    .find(|i| i.task.id == id)
                    .map(|i| i.is_torrent)
                    .unwrap_or(false);
                if is_torrent {
                    if let Some(item) = self.tasks.iter_mut().find(|i| i.task.id == id) {
                        item.task.status = DownloadStatus::Queued;
                    }
                    let torrents = Arc::clone(&self.torrents);
                    return Task::perform(
                        async move { torrents.resume(id).await.map_err(|e| e.to_string()) },
                        |res| match res {
                            Ok(()) => Message::ActionFailed(String::new()),
                            Err(e) => Message::ActionFailed(e),
                        },
                    );
                }
                if let Some(item) = self.tasks.iter_mut().find(|i| i.task.id == id) {
                    item.task.status = DownloadStatus::Queued;
                    let task = item.task.clone();
                    let manager = Arc::clone(&self.manager);
                    return Task::perform(
                        async move { manager.start(task).await.map_err(|e| e.to_string()) },
                        |res| match res { Ok(()) => Message::ActionFailed(String::new()), Err(e) => Message::ActionFailed(e) },
                    );
                }
                Task::none()
            }
            Message::StopAll => {
                let ids: Vec<Uuid> = self.tasks.iter()
                    .filter(|i| matches!(i.task.status, DownloadStatus::Downloading | DownloadStatus::Probing))
                    .map(|i| i.task.id)
                    .collect();
                let manager = Arc::clone(&self.manager);
                Task::perform(
                    async move {
                        for id in ids { let _ = manager.pause(id).await; }
                        Ok::<(), String>(())
                    },
                    |_| Message::ActionFailed(String::new()),
                )
            }
            Message::Remove(id) => {
                let Some(item) = self.tasks.iter().find(|i| i.task.id == id) else {
                    return Task::none();
                };
                if !self.config.confirm_delete.unwrap_or(true) {
                    self.tasks.retain(|i| i.task.id != id);
                    self.multi_select.remove(&id);
                    if self.selected_task == Some(id) {
                        self.selected_task = None;
                    }
                    return self.persist_tasks();
                }
                let path = item.task.destination.clone();
                let has_file = path.exists() || item.task.part_path().exists();
                self.delete_confirm = Some(DeleteConfirm {
                    ids: vec![id],
                    name: item.task.filename.clone(),
                    path,
                    has_file,
                });
                Task::none()
            }
            Message::DeleteHistoryOnly => {
                let ids = self
                    .delete_confirm
                    .as_ref()
                    .map(|c| c.ids.clone())
                    .unwrap_or_default();
                if !ids.is_empty() {
                    self.tasks.retain(|i| !ids.contains(&i.task.id));
                    for id in ids {
                        self.multi_select.remove(&id);
                        if self.selected_task == Some(id) {
                            self.selected_task = None;
                        }
                    }
                }
                self.delete_confirm = None;
                self.persist_tasks()
            }
            Message::DeleteWithFile => {
                let ids = self
                    .delete_confirm
                    .as_ref()
                    .map(|c| c.ids.clone())
                    .unwrap_or_default();
                if ids.is_empty() {
                    self.delete_confirm = None;
                    return Task::none();
                }
                let targets: Vec<(Uuid, PathBuf, PathBuf, bool)> = self
                    .tasks
                    .iter()
                    .filter(|i| ids.contains(&i.task.id))
                    .map(|i| {
                        (
                            i.task.id,
                            i.task.destination.clone(),
                            i.task.part_path(),
                            i.is_torrent,
                        )
                    })
                    .collect();
                self.tasks.retain(|i| !ids.contains(&i.task.id));
                for id in &ids {
                    self.multi_select.remove(id);
                    if self.selected_task == Some(*id) {
                        self.selected_task = None;
                    }
                }
                self.delete_confirm = None;
                let persist = self.persist_tasks();
                let manager = Arc::clone(&self.manager);
                let torrents = Arc::clone(&self.torrents);
                let remove = Task::perform(
                    async move {
                        let mut errs: Vec<String> = Vec::new();
                        for (id, dest, part, was_torrent) in targets {
                            if was_torrent {
                                let _ = torrents.remove(id, true).await;
                            } else {
                                let _ = manager.pause(id).await;
                            }
                            for p in [part, dest] {
                                if p.exists() {
                                    if let Err(e) = trash::delete(&p).or_else(|_| std::fs::remove_file(&p)) {
                                        errs.push(format!("{}: {e}", p.display()));
                                    }
                                }
                            }
                        }
                        if errs.is_empty() { Ok(()) } else { Err(errs.join("; ")) }
                    },
                    |res| match res {
                        Ok(()) => Message::ActionFailed(String::new()),
                        Err(err) => Message::ActionFailed(format!("Gagal hapus file: {err}")),
                    },
                );
                Task::batch([persist, remove])
            }
            Message::DeleteCancel => {
                self.delete_confirm = None;
                Task::none()
            }
            Message::OpenFolder(path) => {
                let dir = path.parent().unwrap_or(&path).to_path_buf();
                let _ = std::process::Command::new("explorer").arg(dir).spawn();
                Task::none()
            }
            Message::ActionFailed(err) => {
                if !err.is_empty() { self.error_banner = Some(err); }
                Task::none()
            }
            Message::EngineEvent(event) => {
                let persist = matches!(event,
                    DownloadEvent::Paused { .. } | DownloadEvent::Completed { .. } | DownloadEvent::Failed { .. } | DownloadEvent::Checkpoint { .. }
                );
                self.handle_engine_event(event);
                if persist { self.persist_tasks() } else { Task::none() }
            }
        }
    }


    fn handle_torrent_event(&mut self, event: cdm_core::TorrentEvent) -> Task<Message> {
        match event {
            cdm_core::TorrentEvent::Added { id, name, total_bytes } => {
                if let Some(item) = self.tasks.iter_mut().find(|i| i.task.id == id) {
                    item.task.filename = name;
                    item.task.total_bytes = Some(total_bytes);
                    item.task.status = DownloadStatus::Downloading;
                }
                self.persist_tasks()
            }
            cdm_core::TorrentEvent::Progress { id, stats } => {
                if let Some(item) = self.tasks.iter_mut().find(|i| i.task.id == id) {
                    item.task.downloaded_bytes = stats.progress_bytes;
                    if stats.total_bytes > 0 {
                        item.task.total_bytes = Some(stats.total_bytes);
                    }
                    item.speed_bps = stats.down_speed_bps;
                    item.upload_bps = stats.up_speed_bps;
                    item.peers = stats.peers_live;
                    if stats.finished {
                        item.task.status = DownloadStatus::Completed;
                    } else if stats.paused {
                        item.task.status = DownloadStatus::Paused;
                    } else {
                        item.task.status = DownloadStatus::Downloading;
                    }
                }
                Task::none()
            }
            cdm_core::TorrentEvent::Completed { id } => {
                if let Some(item) = self.tasks.iter_mut().find(|i| i.task.id == id) {
                    item.task.status = DownloadStatus::Completed;
                    item.speed_bps = 0;
                    item.upload_bps = 0;
                    if let Some(total) = item.task.total_bytes {
                        item.task.downloaded_bytes = total;
                    }
                }
                self.persist_tasks()
            }
            cdm_core::TorrentEvent::Paused { id } => {
                if let Some(item) = self.tasks.iter_mut().find(|i| i.task.id == id) {
                    item.task.status = DownloadStatus::Paused;
                    item.speed_bps = 0;
                }
                Task::none()
            }
            cdm_core::TorrentEvent::Failed { id, error } => {
                if let Some(item) = self.tasks.iter_mut().find(|i| i.task.id == id) {
                    item.task.status = DownloadStatus::Failed(error);
                    item.speed_bps = 0;
                }
                Task::none()
            }
        }
    }

    fn handle_options_message(&mut self, msg: options::OptionsMessage) -> Task<Message> {
        match msg {
            options::OptionsMessage::Close => { self.options.open = false; Task::none() }
            options::OptionsMessage::MaxConcurrentChanged(v) => { self.options.max_concurrent = v; Task::none() }
            options::OptionsMessage::SpeedLimitChanged(v) => { self.options.speed_limit = v; Task::none() }
            options::OptionsMessage::TorrentPortChanged(v) => { self.options.torrent_port = v; Task::none() }
            options::OptionsMessage::ConfirmDeleteToggled(v) => { self.options.confirm_delete = v; Task::none() }
            options::OptionsMessage::ClipboardWatched(v) => { self.options.clipboard_watch = v; Task::none() }
            options::OptionsMessage::ProxyChanged(v) => {
                self.options.proxy = v;
                if v == options::ProxyChoice::System && self.options.system_proxy_info.is_empty() {
                    self.options.system_proxy_info = cdm_core::proxy::system_proxy_display()
                        .unwrap_or_else(|| "tidak ada (koneksi langsung)".into());
                }
                Task::none()
            }
            options::OptionsMessage::ProxyUrlChanged(v) => { self.options.proxy_url = v; Task::none() }
            options::OptionsMessage::ProxyBypassChanged(v) => { self.options.proxy_bypass = v; Task::none() }
            options::OptionsMessage::ProxyGetSystem => {
                let info = cdm_core::proxy::system_proxy_display();
                self.options.proxy = options::ProxyChoice::System;
                self.options.system_proxy_info = info
                    .unwrap_or_else(|| "tidak ada (koneksi langsung)".into());
                Task::none()
            }
            options::OptionsMessage::CategoryDirChanged(cat, dir) => {
                if let Some(slot) = self.options.category_dirs.iter_mut().find(|(c, _)| *c == cat) {
                    slot.1 = dir;
                }
                Task::none()
            }
            options::OptionsMessage::SiteRuleChanged(idx, field, value) => {
                if let Some(row) = self.options.site_rules.get_mut(idx) {
                    match field {
                        0 => row.0 = value,
                        1 => row.1 = value,
                        2 => row.2 = value,
                        3 => row.3 = value,
                        _ => {}
                    }
                }
                Task::none()
            }
            options::OptionsMessage::SiteRuleAdd => {
                self.options.site_rules.push((
                    String::new(),
                    String::new(),
                    String::new(),
                    String::new(),
                ));
                Task::none()
            }
            options::OptionsMessage::SiteRuleRemove(idx) => {
                if idx < self.options.site_rules.len() {
                    self.options.site_rules.remove(idx);
                }
                Task::none()
            }
            options::OptionsMessage::Save => {
                let maxc: usize = self.options.max_concurrent.trim().parse().unwrap_or(3).max(1);
                self.config.max_concurrent = Some(maxc);
                let kbps: u64 = self.options.speed_limit.trim().parse().unwrap_or(0);
                let bps = if kbps == 0 { None } else { Some(kbps * 1024) };
                self.speed_limit = SpeedLimitOption::from_bps(bps);
                self.config.speed_limit_bps = bps;
                self.manager.set_speed_limit(bps);
                self.config.torrent_port = self.options.torrent_port.trim().parse().ok();
                self.config.confirm_delete = Some(self.options.confirm_delete);
                self.config.clipboard_watch = Some(self.options.clipboard_watch);
                for (cat, dir) in &self.options.category_dirs {
                    if !dir.trim().is_empty() {
                        self.config.category_dirs.insert(cat.clone(), dir.clone());
                    }
                }
                let mut rules = std::collections::HashMap::new();
                for (host, ua, referrer, conn) in &self.options.site_rules {
                    let host = host.trim().to_ascii_lowercase();
                    if host.is_empty() {
                        continue;
                    }
                    let ua = ua.trim();
                    let referrer = referrer.trim();
                    let connections = conn.trim().parse::<u8>().ok().map(|c| c.clamp(1, 16));
                    if ua.is_empty() && referrer.is_empty() && connections.is_none() {
                        continue;
                    }
                    rules.insert(
                        host,
                        SiteRule {
                            user_agent: (!ua.is_empty()).then(|| ua.to_string()),
                            referrer: (!referrer.is_empty()).then(|| referrer.to_string()),
                            connections,
                        },
                    );
                }
                self.config.site_rules = rules;
                self.manager.set_site_rules(self.config.site_rules.clone());
                self.config.proxy_mode = Some(self.options.proxy.key().to_string());
                let purl = self.options.proxy_url.trim().to_string();
                let pbypass = self.options.proxy_bypass.trim().to_string();
                self.config.proxy_url = (!purl.is_empty()).then(|| purl.clone());
                self.config.proxy_bypass = (!pbypass.is_empty()).then(|| pbypass.clone());
                let mode = match self.options.proxy {
                    options::ProxyChoice::System => cdm_core::proxy::ProxyMode::System,
                    options::ProxyChoice::Direct => cdm_core::proxy::ProxyMode::Direct,
                    options::ProxyChoice::Manual => cdm_core::proxy::ProxyMode::Manual {
                        url: purl,
                        bypass: pbypass,
                    },
                };
                cdm_core::proxy::set(mode);
                self.manager.rebuild_client();
                save_config_sync(&self.config);
                self.options.open = false;
                Task::none()
            }
        }
    }

    fn handle_scheduler_message(&mut self, msg: scheduler::SchedulerMessage) -> Task<Message> {
        use scheduler::SchedulerMessage as M;
        match msg {
            M::Open => { self.scheduler.open = true; Task::none() }
            M::Close => { self.scheduler.open = false; Task::none() }
            M::NewStartChanged(v) => { self.scheduler.new_start = v; Task::none() }
            M::NewStopChanged(v) => { self.scheduler.new_stop = v; Task::none() }
            M::NewActionChanged(v) => { self.scheduler.new_action = v; Task::none() }
            M::Add => {
                let start = self.scheduler.new_start.trim().to_string();
                if start.is_empty() {
                    self.error_banner = Some("Jam mulai jadwal tidak boleh kosong.".into());
                    return Task::none();
                }
                let id = self.scheduler.next_id;
                self.scheduler.next_id += 1;
                self.scheduler.schedules.push(scheduler::Schedule {
                    id,
                    start_time: start,
                    stop_time: self.scheduler.new_stop.trim().to_string(),
                    enabled: true,
                    action: self.scheduler.new_action.clone(),
                    last_triggered: String::new(),
                });
                Task::none()
            }
            M::Toggle(id) => {
                if let Some(s) = self.scheduler.schedules.iter_mut().find(|s| s.id == id) {
                    s.enabled = !s.enabled;
                }
                Task::none()
            }
            M::Remove(id) => {
                self.scheduler.schedules.retain(|s| s.id != id);
                Task::none()
            }
        }
    }

    /// Dipanggil tiap detik: cek jadwal scheduler + bersihkan toast + jalankan antrean.
    fn on_tick(&mut self) -> Task<Message> {
        if let Some((_, at)) = &self.status_message {
            if at.elapsed() > std::time::Duration::from_secs(8) {
                self.status_message = None;
            }
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let _ = now;
        let now_hhmm = chrono::Local::now().format("%H:%M").to_string();
        let mut fired: Vec<(u32, String)> = Vec::new();
        for s in self.scheduler.schedules.iter_mut() {
            if !s.enabled {
                continue;
            }
            if scheduler::time_matches(&s.start_time, &now_hhmm) && s.last_triggered != now_hhmm {
                s.last_triggered = now_hhmm.clone();
                fired.push((s.id, s.action.clone()));
            }
            if !s.stop_time.is_empty()
                && scheduler::time_matches(&s.stop_time, &now_hhmm)
                && s.last_triggered != format!("stop:{now_hhmm}")
            {
                s.last_triggered = format!("stop:{now_hhmm}");
                fired.push((s.id, "stop".into()));
            }
        }
        self.clip_ticks = self.clip_ticks.wrapping_add(1);
        let clip_task = if self.config.clipboard_watch.unwrap_or(true)
            && self.info.is_none()
            && self.clip_ticks % 2 == 0
        {
            iced::clipboard::read().map(Message::Clipboard)
        } else {
            Task::none()
        };
        let mut out = clip_task;
        for (_id, action) in fired {
            if action == "start" {
                out = Task::batch([out, self.update(Message::StartQueue)]);
            } else {
                out = Task::batch([out, self.update(Message::StopQueue)]);
            }
        }
        // Antrean: mulai task Queued yang belum aktif; engine menegakkan batas paralel.
        if self.queue_running {
            let queued: Vec<DownloadTask> = self
                .tasks
                .iter()
                .filter(|i| !i.is_torrent && matches!(i.task.status, DownloadStatus::Queued))
                .map(|i| i.task.clone())
                .collect();
            if !queued.is_empty() {
                let manager = Arc::clone(&self.manager);
                let start = Task::perform(
                    async move {
                        for task in queued {
                            let _ = manager.start(task).await;
                        }
                    },
                    |_| Message::ActionFailed(String::new()),
                );
                out = Task::batch([out, start]);
            }
        }
        out
    }

    fn open_preview(&mut self) -> Task<Message> {
        let visible: Vec<DownloadItem> = self
            .tasks
            .iter()
            .filter(|i| self.selected.matches_task(&i.task, i.is_torrent))
            .cloned()
            .collect();
        let mut items: Vec<preview::PreviewItem> = Vec::new();
        for it in &visible {
            items.push(preview::PreviewItem {
                name: it.task.filename.clone(),
                size: it.task.total_bytes,
                kind: if it.is_torrent { "Torrent".into() } else { "Web".into() },
            });
        }
        let torrent_ids: Vec<Uuid> = visible.iter().filter(|i| i.is_torrent).map(|i| i.task.id).collect();
        let torrents = Arc::clone(&self.torrents);
        let title = format!("Preview ({} item)", items.len());
        let subtitle = if torrent_ids.is_empty() {
            "Daftar file di kategori terpilih".to_string()
        } else {
            "Termasuk isi file torrent".to_string()
        };
        self.preview = preview::PreviewState {
            open: true,
            title,
            subtitle,
            items,
            error: None,
        };
        if torrent_ids.is_empty() {
            return Task::none();
        }
        Task::perform(
            async move {
                let mut extra = Vec::new();
                for id in torrent_ids {
                    for (name, len) in torrents.files(id).await {
                        extra.push((name, len));
                    }
                }
                extra
            },
            Message::TorrentFilesLoaded,
        )
    }

    fn handle_engine_event(&mut self, event: DownloadEvent) {
        match event {
            DownloadEvent::Started { id, filename, total_bytes } => {
                if let Some(item) = self.tasks.iter_mut().find(|i| i.task.id == id) {
                    if item.task.filename != filename {
                        let dir = item
                            .task
                            .save_dir
                            .clone()
                            .filter(|s| !s.trim().is_empty())
                            .map(PathBuf::from)
                            .or_else(|| item.task.destination.parent().map(|p| p.to_path_buf()));
                        if let Some(dir) = dir {
                            item.task.destination = dir.join(&filename);
                        }
                    }
                    item.task.filename = filename;
                    item.task.total_bytes = total_bytes;
                    item.task.status = DownloadStatus::Downloading;
                }
            }
            DownloadEvent::Progress { id, downloaded_bytes, total_bytes, speed_bps } => {
                if let Some(item) = self.tasks.iter_mut().find(|i| i.task.id == id) {
                    item.task.downloaded_bytes = downloaded_bytes;
                    item.task.total_bytes = total_bytes;
                    item.speed_bps = speed_bps;
                }
            }
            DownloadEvent::Checkpoint { id, downloaded_bytes, segments } => {
                if let Some(item) = self.tasks.iter_mut().find(|i| i.task.id == id) {
                    item.task.downloaded_bytes = downloaded_bytes;
                    if !segments.is_empty() {
                        item.task.segments = segments;
                    }
                }
            }
            DownloadEvent::Paused { id, task } => {
                if let Some(item) = self.tasks.iter_mut().find(|i| i.task.id == id) {
                    item.task = task; item.speed_bps = 0;
                }
            }
            DownloadEvent::Completed { id } => {
                if let Some(item) = self.tasks.iter_mut().find(|i| i.task.id == id) {
                    item.task.status = DownloadStatus::Completed;
                    item.speed_bps = 0;
                    if let Some(total) = item.task.total_bytes {
                        item.task.downloaded_bytes = total;
                    }
                    let done_name = item.task.filename.clone();
                    self.status_message = Some((
                        format!("Selesai: {done_name}"),
                        std::time::Instant::now(),
                    ));
                }
            }
            DownloadEvent::Failed { id, error } => {
                if let Some(item) = self.tasks.iter_mut().find(|i| i.task.id == id) {
                    item.task.status = DownloadStatus::Failed(error.clone());
                    item.speed_bps = 0;
                    let fail_name = item.task.filename.clone();
                    self.error_banner = Some(format!("Gagal: {fail_name} — {error}"));
                }
            }
        }
    }

    fn selected_item(&self) -> Option<&DownloadItem> {
        self.selected_task
            .and_then(|id| self.tasks.iter().find(|i| i.task.id == id))
    }

    fn total_speed(&self) -> u64 {
        self.tasks.iter().map(|i| i.speed_bps).sum()
    }

    fn active_count(&self) -> usize {
        self.tasks.iter().filter(|i| matches!(i.task.status,
            DownloadStatus::Downloading | DownloadStatus::Probing | DownloadStatus::Queued
        )).count()
    }

    // ─── View ─────────────────────────────────────────────────────────────────

    fn theme(&self) -> Theme {
        theme::app_theme()
    }

    fn view(&self) -> Element<'_, Message> {
        let menubar = self.view_menubar();
        let toolbar = self.view_toolbar();
        let add_bar = if self.show_add_bar { Some(self.view_add_bar()) } else { None };
        let error: Option<Element<'_, Message>> = self.error_banner.as_ref().map(|err| {
            container(text(format!("Error: {err}")).size(13))
                .padding([6, 14])
                .width(Length::Fill)
                .style(theme::error_style)
                .into()
        });

        let sidebar = self.view_sidebar();
        let table = self.view_table();
        let statusbar = self.view_statusbar();

        let content_area: Element<'_, Message> = row![sidebar, table].height(Length::Fill).into();

        let torrent_bar = if self.show_add_torrent { Some(self.view_add_torrent_bar()) } else { None };
        let selection_bar = if !self.multi_select.is_empty() {
            Some(self.view_selection_bar())
        } else {
            None
        };

        let mut root = column![menubar, toolbar];
        if let Some(bar) = add_bar { root = root.push(bar); }
        if let Some(bar) = torrent_bar { root = root.push(bar); }
        if let Some(bar) = selection_bar { root = root.push(bar); }
        if let Some(err) = error { root = root.push(err); }
        root = root.push(content_area).push(statusbar);

        let base: Element<'_, Message> = container(root)
            .width(Length::Fill)
            .height(Length::Fill)
            .into();

        let mut top: Element<'_, Message> = base;
        if let Some(dropdown) = self.view_menu_dropdown() {
            top = iced::widget::stack![top, dropdown].into();
        }
        if self.show_about {
            top = iced::widget::stack![top, self.view_about_modal()].into();
        }
        if self.info.is_some() {
            top = iced::widget::stack![top, self.view_info_dialog()].into();
        }
        if self.delete_confirm.is_some() {
            top = iced::widget::stack![top, self.view_confirm_delete()].into();
        }
        if self.options.open {
            top = iced::widget::stack![top, self.options.view().map(Message::OptionsMessage)].into();
        }
        if self.scheduler.open {
            top = iced::widget::stack![top, self.scheduler.view().map(Message::SchedulerMessage)].into();
        }
        if self.preview.open {
            top = iced::widget::stack![top, self.preview.view().map(Message::PreviewMessage)].into();
        }
        if self.clip_grab.is_some() {
            top = iced::widget::stack![top, self.view_clip_grab()].into();
        }
        if self.rename.is_some() {
            top = iced::widget::stack![top, self.view_rename_dialog()].into();
        }
        if self.context_menu.is_some() {
            top = iced::widget::stack![top, self.view_context_menu()].into();
        }
        top
    }

    fn view_menubar(&self) -> Element<'_, Message> {
        let menus: [(MenuKind, &'static str); 5] = [
            (MenuKind::Tasks, "Tasks"),
            (MenuKind::File, "File"),
            (MenuKind::Downloads, "Downloads"),
            (MenuKind::View, "View"),
            (MenuKind::Help, "Help"),
        ];

        let mut bar = row![].spacing(0).align_y(Alignment::Center);
        for (kind, label) in menus {
            let active = self.open_menu == Some(kind);
            bar = bar.push(
                button(
                    container(text(label).size(12).color(if active {
                        theme::text()
                    } else {
                        theme::text_dim()
                    }))
                    .padding([3, 0])
                    .width(Length::Fill)
                    .align_x(Alignment::Center),
                )
                .padding(0)
                .width(Length::Fixed(MENU_W))
                .style(theme::menubar_btn_style(active))
                .on_press(Message::ToggleMenu(kind)),
            );
        }

        container(bar)
            .padding([2, MENUBAR_PAD_X])
            .width(Length::Fill)
            .style(theme::menubar_style)
            .into()
    }

    fn view_menu_dropdown(&self) -> Option<Element<'_, Message>> {
        let open = self.open_menu?;
        let idx = match open {
            MenuKind::Tasks => 0.0,
            MenuKind::File => 1.0,
            MenuKind::Downloads => 2.0,
            MenuKind::View => 3.0,
            MenuKind::Help => 4.0,
        };
        let offset = MENUBAR_PAD_X as f32 + idx * MENU_W;

        let items: Vec<(&'static str, Message)> = match open {
            MenuKind::Tasks => vec![
                ("Add URL", Message::ToggleAddBar),
                ("Add Torrent", Message::ToggleAddTorrent),
                ("Start Queue", Message::StartQueue),
                ("Stop Queue", Message::StopQueue),
                ("Stop All", Message::StopAll),
                ("Delete Completed", Message::DeleteCompleted),
            ],
            MenuKind::File => vec![
                ("Open Download Folder", Message::OpenFolder(PathBuf::from(self.save_dir_input.clone()))),
                ("Options", Message::ShowOptions),
                ("Scheduler", Message::SchedulerMessage(scheduler::SchedulerMessage::Open)),
                ("Exit", Message::Exit),
            ],
            MenuKind::Downloads => {
                let mut items: Vec<(&'static str, Message)> = Vec::new();
                if let Some(it) = self.selected_item() {
                    if matches!(it.task.status, DownloadStatus::Completed) {
                        items.push(("Open File", Message::OpenFile(it.task.destination.clone())));
                        items.push(("Verify Checksum", Message::VerifyChecksum(it.task.id)));
                    }
                    items.push(("Copy URL", Message::CopyUrl(it.task.url.clone())));
                    if !it.is_torrent {
                        items.push(("Redownload", Message::Redownload(it.task.id)));
                    }
                }
                items.push(("Resume All", Message::ResumeAll));
                items.push(("Retry Failed", Message::RetryFailed));
                items.push(("Stop All", Message::StopAll));
                items.push(("Delete Selected", Message::DeleteSelected));
                items.push(("Delete Completed", Message::DeleteCompleted));
                items.push(("Delete Missing", Message::DeleteCompletedFiles));
                items.push(("Preview", Message::Preview));
                items
            }
            MenuKind::View => vec![
                ("Reload List", Message::Reload),
                ("Toggle Add Bar", Message::ToggleAddBar),
                ("Toggle Sidebar", Message::ToggleSidebar),
                ("Clear Filter", Message::ClearFilter),
            ],
            MenuKind::Help => vec![("About CDM", Message::ToggleAbout)],
        };

        let mut panel = column![].spacing(0).width(Length::Fill);
        for (label, msg) in items {
            panel = panel.push(
                button(
                    container(text(label).size(12).color(theme::text()))
                        .padding([5, 10])
                        .width(Length::Fill),
                )
                .padding(0)
                .width(Length::Fill)
                .style(theme::menu_item_style())
                .on_press(msg),
            );
        }

        Some(
            container(
                container(panel)
                    .width(Length::Fixed(200.0))
                    .padding([4, 0])
                    .style(theme::menu_panel_style()),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Start)
            .align_y(Alignment::Start)
            .padding(iced::Padding { top: 26.0, right: 0.0, bottom: 0.0, left: offset })
            .into(),
        )
    }

    fn view_confirm_delete(&self) -> Element<'_, Message> {
        let Some(c) = self.delete_confirm.as_ref() else {
            return iced::widget::horizontal_space().into();
        };

        let detail: Element<'_, Message> = if c.path.as_os_str().is_empty() {
            text(format!("{} entri selesai di daftar.", c.name))
                .size(12)
                .color(theme::text_dim())
                .into()
        } else {
            text(c.path.display().to_string())
                .size(11)
                .color(theme::text_dim())
                .into()
        };

        let warn: Element<'_, Message> = if c.has_file {
            text("Pilih \"Hapus dengan file\" untuk ikut membuang file di disk. Tindakan ini tidak bisa dibatalkan.")
                .size(11)
                .color(theme::text_dim())
                .into()
        } else {
            text("File tidak ditemukan di disk; hanya entri daftar yang dihapus.")
                .size(11)
                .color(theme::text_dim())
                .into()
        };

        let body = column![
            row![
                icon("\u{e872}", 18.0).color(theme::accent_red()),
                text("Hapus dari daftar?").size(14),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            horizontal_rule(1),
            text(format!("File: {}", c.name)).size(12),
            detail,
            warn,
            row![
                iced::widget::horizontal_space(),
                button(text("Hapus Riwayat").size(12))
                    .padding([6, 12])
                    .on_press(Message::DeleteHistoryOnly),
                if c.has_file {
                    button(text("Hapus dengan File").size(12))
                        .padding([6, 14])
                        .style(theme::danger_btn_style())
                        .on_press(Message::DeleteWithFile)
                } else {
                    button(text("Hapus dengan File").size(12))
                        .padding([6, 14])
                        .style(theme::toolbar_btn_style(false))
                },
                button(text("Cancel").size(12))
                    .padding([6, 12])
                    .on_press(Message::DeleteCancel),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        ]
        .spacing(10)
        .width(Length::Fill);

        let card: Element<'_, Message> = container(body)
            .padding(14)
            .width(Length::Fixed(460.0))
            .style(theme::modal_style())
            .into();

        container(card)
            .width(Length::Fill)
            .height(Length::Fill)
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .style(theme::dim_backdrop())
            .into()
    }

    fn view_info_dialog(&self) -> Element<'_, Message> {
        let Some(d) = self.info.as_ref() else {
            return iced::widget::horizontal_space().into();
        };

        let label = |s: &'static str| text(s).size(11).color(theme::text_dim());

        let size_text = match d.size {
            Some(n) => format_bytes(n),
            None if d.probing => "Mengukur...".to_string(),
            None => "--".to_string(),
        };
        let free_text = match d.free_bytes {
            Some(n) => format!("Free: {}", format_bytes(n)),
            None => String::new(),
        };

        const CATEGORIES: [FileCategory; 8] = FileCategory::ALL;

        let form = column![
            label("URL"),
            text_input("https://...", &d.url)
                .on_input(Message::InfoUrlChanged)
                .on_submit(Message::InfoUrlSubmit)
                .padding([6, 8])
                .size(12)
            .style(theme::text_input_style),
            row![
                column![
                    label("Category"),
                    pick_list(&CATEGORIES[..], Some(d.category), Message::InfoCategoryChanged)
                        .text_size(12)
                        .padding([4, 8])
                        .width(Length::Fill)
                    .style(theme::pick_list_style).menu_style(theme::menu_style),
                ]
                .spacing(3)
                .width(Length::Fill),
                column![
                    label("Save to"),
                    text_input("Folder", &d.save_dir)
                        .on_input(Message::InfoDirChanged)
                        .padding([6, 8])
                        .size(12)
                        .width(Length::Fill)
                    .style(theme::text_input_style),
                ]
                .spacing(3)
                .width(Length::Fill),
                button(icon("\u{e2c8}", 16.0))
                    .padding([6, 8])
                    .on_press(Message::InfoPickFolder),
            ]
            .spacing(8)
            .align_y(Alignment::End),
            label("File name"),
            text_input("nama file", &d.filename)
                .on_input(Message::InfoFilenameChanged)
                .padding([6, 8])
                .size(12)
            .style(theme::text_input_style),
            checkbox("Remember this path for this category", d.remember)
                .on_toggle(Message::InfoRememberToggled)
                .size(14)
                .text_size(11)
            .style(theme::checkbox_style),
            label("Description"),
            text_input("(opsional)", &d.description)
                .on_input(Message::InfoDescriptionChanged)
                .padding([6, 8])
                .size(12)
            .style(theme::text_input_style),
            label("Mirror URL (opsional, pisahkan spasi)"),
            text_input("https://mirror.example/file.bin", &d.mirrors)
                .on_input(Message::InfoMirrorsChanged)
                .padding([6, 8])
                .size(12)
            .style(theme::text_input_style),
            label("Server"),
            text(format!(
                "{}  {}",
                if d.supports_range { "Multi-koneksi" } else { "Single-koneksi" },
                if d.probing { "• memeriksa..." } else { "" }
            ))
            .size(11)
            .color(theme::text_dim()),
            {
                let mut info_lines: Vec<String> = Vec::new();
                if let Some(v) = d.etag.as_deref() {
                    info_lines.push(format!("ETag: {}", truncate_text(v, 44)));
                }
                if let Some(v) = d.last_modified.as_deref() {
                    info_lines.push(format!("Last-Modified: {}", truncate_text(v, 36)));
                }
                if let Some(v) = d.server_checksum.as_deref() {
                    info_lines.push(format!("Checksum: {}", truncate_text(v, 46)));
                }
                if !d.probed_url.is_empty() && d.probed_url != d.url.trim() {
                    info_lines.push(format!("URL akhir: {}", truncate_text(&d.probed_url, 48)));
                }
                column(
                    info_lines
                        .into_iter()
                        .map(|line| text(line).size(10).color(theme::text_dim()).into())
                        .collect::<Vec<Element<'_, Message>>>(),
                )
                .spacing(2)
            },
        ]
        .spacing(6)
        .width(Length::FillPortion(3));

        let preview = column![
            icon("\u{e24d}", 44.0).color(theme::text_dim()),
            text(size_text).size(13),
            text(free_text).size(11).color(theme::text_dim()),
            button(text("Preview").size(11))
                .padding([5, 12])
                .style(theme::toolbar_btn_style(false)),
        ]
        .spacing(6)
        .align_x(Alignment::Center)
        .width(Length::FillPortion(1));

        let error: Option<Element<'_, Message>> = d.error.as_ref().map(|err| {
            container(text(format!("Error: {err}")).size(11).color(theme::accent_red()))
                .padding([4, 8])
                .width(Length::Fill)
                .style(theme::error_style)
                .into()
        });

        let mut body = column![
            row![
                icon("\u{f090}", 18.0).color(theme::accent_blue()),
                text("Download File Info").size(14),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            horizontal_rule(1),
            row![form, preview].spacing(14),
        ]
        .spacing(10)
        .width(Length::Fill);
        if let Some(err) = error { body = body.push(err); }
        body = body.push(
            row![
                iced::widget::horizontal_space(),
                button(text("Download Later").size(12))
                    .padding([6, 12])
                    .style(theme::toolbar_btn_style(false))
                    .on_press(Message::InfoLater),
                button(text("Start Download").size(12))
                    .padding([6, 14])
                    .style(theme::toolbar_btn_style(true))
                    .on_press(Message::InfoStart),
                button(text("Cancel").size(12))
                    .padding([6, 12])
                    .style(theme::toolbar_btn_style(false))
                    .on_press(Message::InfoCancel),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        );

        let card: Element<'_, Message> = container(body)
            .padding(14)
            .width(Length::Fixed(560.0))
            .style(theme::modal_style())
            .into();

        container(card)
            .width(Length::Fill)
            .height(Length::Fill)
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .style(theme::dim_backdrop())
            .into()
    }

    fn view_about_modal(&self) -> Element<'_, Message> {
        let card: Element<'_, Message> = container(
            column![
                row![
                    icon("\u{f090}", 22.0).color(theme::accent_blue()),
                    text("Central Download Manager").size(16),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
                text("Versi 0.1.0").size(12).color(theme::text_dim()),
                horizontal_rule(1),
                text("Download manager ringan dengan multi-koneksi, resume, dan antrean.")
                    .size(12)
                    .color(theme::text_dim()),
                text("Rust + iced 0.13  \u{2022}  Tokio  \u{2022}  Reqwest").size(12).color(theme::text_dim()),
                checkbox("Jalankan otomatis saat Windows menyala", self.autostart)
                    .on_toggle(Message::ToggleAutostart)
                    .size(14)
                    .text_size(12)
                .style(theme::checkbox_style),
                row![
                    iced::widget::horizontal_space(),
                    button(text("Tutup").size(12))
                        .padding([5, 16])
                        .on_press(Message::ToggleAbout),
                ],
            ]
            .spacing(8)
            .width(Length::Fill),
        )
        .padding(16)
        .width(Length::Fixed(380.0))
        .style(theme::modal_style())
        .into();

        container(card)
            .width(Length::Fill)
            .height(Length::Fill)
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .style(theme::dim_backdrop())
            .into()
    }

    fn view_selection_bar(&self) -> Element<'_, Message> {
        container(
            row![
                icon("\u{e835}", 15.0).color(theme::accent_blue()),
                text(format!("{} dipilih", self.multi_select.len()))
                    .size(12)
                    .color(theme::accent_blue()),
                button(text("Pause").size(12))
                    .padding([4, 10])
                    .style(theme::toolbar_btn_style(false))
                    .on_press(Message::BulkPause),
                button(text("Resume").size(12))
                    .padding([4, 10])
                    .style(theme::toolbar_btn_style(false))
                    .on_press(Message::BulkResume),
                button(text("Remove").size(12))
                    .padding([4, 10])
                    .style(theme::danger_btn_style())
                    .on_press(Message::BulkRemove),
                iced::widget::horizontal_space(),
                button(text("Clear Selection").size(12))
                    .padding([4, 10])
                    .style(theme::toolbar_btn_style(false))
                    .on_press(Message::ClearMultiSelect),
            ]
            .spacing(8)
            .align_y(Alignment::Center)
            .padding([5, 12]),
        )
        .width(Length::Fill)
        .style(theme::header_row_style)
        .into()
    }

    fn view_clip_grab(&self) -> Element<'_, Message> {
        let Some(g) = self.clip_grab.as_ref() else {
            return iced::widget::horizontal_space().into();
        };
        let checked_count = g.urls.iter().filter(|(_, c)| *c).count();
        let mut list = column![].spacing(4);
        for (i, (url, checked)) in g.urls.iter().enumerate() {
            list = list.push(
                checkbox(truncate_text(url, 68), *checked)
                    .on_toggle(move |_| Message::ClipGrabToggle(i))
                    .size(14)
                    .text_size(11)
                    .style(theme::checkbox_style),
            );
        }
        let body = column![
            row![
                icon("\u{e14d}", 18.0).color(theme::accent_blue()),
                text("URL dari clipboard").size(14),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            horizontal_rule(1),
            text(format!(
                "{} URL ditemukan \u{2022} {} dicentang",
                g.urls.len(),
                checked_count
            ))
            .size(11)
            .color(theme::text_dim()),
            scrollable(container(list).padding([4, 6]))
                .height(Length::Fixed(260.0))
                .style(theme::scrollbar_style),
            row![
                iced::widget::horizontal_space(),
                button(text(format!("Add Selected ({checked_count})")).size(12))
                    .padding([6, 14])
                    .style(theme::toolbar_btn_style(true))
                    .on_press(Message::ClipGrabAddSelected),
                button(text("Cancel").size(12))
                    .padding([6, 12])
                    .on_press(Message::ClipGrabCancel),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        ]
        .spacing(10)
        .width(Length::Fill);

        let card: Element<'_, Message> = container(body)
            .padding(14)
            .width(Length::Fixed(560.0))
            .style(theme::modal_style())
            .into();

        container(card)
            .width(Length::Fill)
            .height(Length::Fill)
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .style(theme::dim_backdrop())
            .into()
    }

    fn view_rename_dialog(&self) -> Element<'_, Message> {
        let Some(r) = self.rename.as_ref() else {
            return iced::widget::horizontal_space().into();
        };
        let label = |s: &'static str| text(s).size(11).color(theme::text_dim());
        let body = column![
            row![
                icon("\u{e24d}", 18.0).color(theme::accent_blue()),
                text("Rename / Move").size(14),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            horizontal_rule(1),
            label("Nama file"),
            text_input("nama-file.bin", &r.filename)
                .on_input(Message::RenameFilenameChanged)
                .on_submit(Message::RenameConfirm)
                .padding([6, 8])
                .size(12)
                .style(theme::text_input_style),
            label("Folder tujuan"),
            row![
                text_input("Folder", &r.save_dir)
                    .on_input(Message::RenameDirChanged)
                    .on_submit(Message::RenameConfirm)
                    .padding([6, 8])
                    .size(12)
                    .width(Length::Fill)
                    .style(theme::text_input_style),
                button(text("Browse...").size(12))
                    .padding([6, 10])
                    .on_press(Message::RenamePickFolder),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
            row![
                iced::widget::horizontal_space(),
                button(text("Simpan").size(12))
                    .padding([6, 14])
                    .style(theme::toolbar_btn_style(true))
                    .on_press(Message::RenameConfirm),
                button(text("Cancel").size(12))
                    .padding([6, 12])
                    .on_press(Message::RenameCancel),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        ]
        .spacing(8)
        .width(Length::Fill);

        let card: Element<'_, Message> = container(body)
            .padding(14)
            .width(Length::Fixed(500.0))
            .style(theme::modal_style())
            .into();

        container(card)
            .width(Length::Fill)
            .height(Length::Fill)
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .style(theme::dim_backdrop())
            .into()
    }

    fn view_toolbar(&self) -> Element<'_, Message> {
        fn btn<'a>(ic: &'static str, label: &'a str, tint: iced::Color, msg: Option<Message>) -> iced::widget::Button<'a, Message> {
            let mut b = button(
                column![
                    icon(ic, 19.0).color(tint),
                    text(label.to_string()).size(9).color(theme::text_dim()),
                ]
                .align_x(Alignment::Center)
                .spacing(2)
                .width(Length::Fill),
            )
            .width(Length::Fixed(68.0))
            .padding([7, 2])
            .style(theme::toolbar_btn_style(false));
            if let Some(m) = msg { b = b.on_press(m); }
            b
        }

        let has_active = self.tasks.iter().any(|i| matches!(i.task.status,
            DownloadStatus::Downloading | DownloadStatus::Probing | DownloadStatus::Queued));
        let has_paused = self.tasks.iter().any(|i| matches!(i.task.status,
            DownloadStatus::Paused | DownloadStatus::Failed(_)));
        let has_completed = self.tasks.iter().any(|i| matches!(i.task.status, DownloadStatus::Completed));
        let has_selected = self.tasks.iter().any(|i| self.selected.matches_task(&i.task, i.is_torrent))
            || !self.multi_select.is_empty();

        // Warna ikon per grup ala referensi: teal (tambah), ungu (tools), pink (hapus), biru (antrean).
        let (c_add, c_tools, c_del, c_queue, c_gray) = (
            theme::icon_teal(),
            theme::icon_purple(),
            theme::icon_pink(),
            theme::icon_blue(),
            theme::text_dim(),
        );
        let items = row![
            btn("\u{e145}", "Add URL", c_add, Some(Message::ToggleAddBar)),
            btn("\u{e896}", "Add Torrent", c_tools, Some(Message::ToggleAddTorrent)),
            btn("\u{e037}", "Resume", c_gray, if has_paused { Some(Message::ResumeAll) } else { None }),
            btn("\u{e034}", "Stop", c_gray, if has_active { Some(Message::StopSelected) } else { None }),
            btn("\u{e034}", "Stop All", c_gray, if has_active { Some(Message::StopAll) } else { None }),
            btn("\u{e872}", "Delete", c_del, if has_selected { Some(Message::DeleteSelected) } else { None }),
            btn("\u{e872}", "Delete Completed", c_del, if has_completed { Some(Message::DeleteCompleted) } else { None }),
            btn("\u{e5cd}", "Delete Missing", c_del, if has_completed { Some(Message::DeleteCompletedFiles) } else { None }),
            btn("\u{f013}", "Options", c_tools, Some(Message::ShowOptions)),
            btn("\u{e8b5}", "Scheduler", c_tools, Some(Message::SchedulerMessage(scheduler::SchedulerMessage::Open))),
            btn("\u{e037}", "Start Queue", c_queue, Some(Message::StartQueue)),
            btn("\u{e034}", "Stop Queue", c_queue, Some(Message::StopQueue)),
            btn("\u{e24d}", "Preview", c_tools, Some(Message::Preview)),
            container(
                column![
                    text("Speed Limit").size(9).color(theme::text_dim()),
                    pick_list(&SpeedLimitOption::ALL[..], Some(self.speed_limit), Message::SelectSpeedLimit)
                        .text_size(11)
                        .padding([3, 6])
                    .style(theme::pick_list_style).menu_style(theme::menu_style),
                ]
                .spacing(2)
                .width(Length::Fixed(104.0)),
            )
            .padding([0, 6]),
        ]
        .spacing(0)
        .align_y(Alignment::Center);

        let toolbar_scroll = scrollable(items)
            .direction(scrollable::Direction::Horizontal(scrollable::Scrollbar::new().width(3)))
            .style(theme::scrollbar_style);

        container(toolbar_scroll)
            .padding([4, 8])
            .width(Length::Fill)
            .style(theme::toolbar_style)
            .into()
    }

    fn view_add_bar(&self) -> Element<'_, Message> {
        container(
            row![
                text_input("URL download (https://...)", &self.url_input)
                    .on_input(Message::UrlChanged)
                    .on_submit(Message::AddDownload)
                    .padding(8)
                    .width(Length::FillPortion(4))
                .style(theme::text_input_style),
                text_input("Folder simpan", &self.save_dir_input)
                    .on_input(Message::SaveDirChanged)
                    .padding(8)
                    .width(Length::FillPortion(2))
                .style(theme::text_input_style),
                button(text("+ Download").size(13)).padding([8, 16]).on_press(Message::AddDownload),
                button(icon("\u{e5cd}", 14.0)).padding([8, 10]).on_press(Message::ToggleAddBar),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        )
        .padding([8, 12])
        .width(Length::Fill)
        .style(theme::header_row_style)
        .into()
    }

    fn view_add_torrent_bar(&self) -> Element<'_, Message> {
        container(
            row![
                text("\u{e896}").size(16.0).color(theme::text_dim()),
                text_input("magnet:?xt=... atau URL .torrent", &self.torrent_input)
                    .on_input(Message::TorrentInputChanged)
                    .on_submit(Message::AddTorrent)
                    .padding(8)
                    .width(Length::Fill)
                .style(theme::text_input_style),
                button(text("+ Torrent").size(13)).padding([8, 16]).on_press(Message::AddTorrent),
                button(icon("\u{e5cd}", 14.0)).padding([8, 10]).on_press(Message::ToggleAddTorrent),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        )
        .padding([8, 12])
        .width(Length::Fill)
        .style(theme::header_row_style)
        .into()
    }

    fn view_sidebar(&self) -> Element<'_, Message> {
        let mut col = column![
            container(
                row![
                    text("Categories").size(11).color(theme::text_dim()),
                    iced::widget::horizontal_space(),
                    button(icon(if self.collapsed { "\u{e5cf}" } else { "\u{e5cd}" }, 12.0))
                        .padding([2, 4])
                        .style(theme::toolbar_btn_style(false))
                        .on_press(Message::ToggleSidebar),
                ]
                .align_y(Alignment::Center)
                .width(Length::Fill),
            )
            .padding([8, 10])
            .width(Length::Fill),
        ]
        .spacing(1);

        if self.collapsed {
            // Mode ciut: hanya baris "All Downloads" yang tampil.
            let all_item = SidebarItem { group: StatusGroup::All, cat: FileCategory::All };
            let total = self.tasks.len();
            let active = self.selected == all_item;
            col = col.push(
                button(
                    row![
                        icon("\u{e5cf}", 14.0).color(theme::text_dim()),
                        icon(group_icon(StatusGroup::All), 14.0),
                        text(format!("All Downloads ({total})")).size(12.5),
                    ]
                    .spacing(5)
                    .align_y(Alignment::Center)
                    .width(Length::Fill),
                )
                .width(Length::Fill)
                .padding([5, 10])
                .style(theme::sidebar_item_style(active))
                .on_press(Message::SelectSidebar(all_item)),
            );
            return container(scrollable(col).width(Length::Fill).style(theme::scrollbar_style))
                .width(Length::Fixed(158.0))
                .height(Length::Fill)
                .style(theme::sidebar_style)
                .into();
        }

        for group in StatusGroup::ALL {
            let total = self.count_group(group);
            let label = if group == StatusGroup::All {
                format!("{} ({})", group.label(), total)
            } else {
                format!("{} ({})", group.label(), total)
            };
            let group_item = SidebarItem { group, cat: FileCategory::All };
            let active = self.selected == group_item;
            let is_open = self.expanded.contains(&group);
            let chevron = if is_open { "\u{e5cf}" } else { "\u{e5ce}" };
            // Baris grup: klik area chevron = buka/tutup, klik label = pilih.
            col = col.push(
                row![
                    button(icon(chevron, 14.0).color(theme::text_dim()))
                        .padding([4, 2])
                        .style(theme::toolbar_btn_style(false))
                        .on_press(Message::ToggleGroup(group)),
                    button(
                        row![
                            icon(group_icon(group), 14.0),
                            text(label).size(12.5),
                        ]
                        .spacing(5)
                        .align_y(Alignment::Center)
                        .width(Length::Fill),
                    )
                    .width(Length::Fill)
                    .padding([5, 2])
                    .style(theme::sidebar_item_style(active))
                    .on_press(Message::SelectSidebar(group_item)),
                ]
                .spacing(2)
                .align_y(Alignment::Center)
                .width(Length::Fill),
            );

            if !is_open {
                continue;
            }

            for cat in FileCategory::ALL.into_iter().skip(1) {
                let item = SidebarItem { group, cat };
                let count = self.tasks.iter().filter(|i| item.matches_task(&i.task, i.is_torrent)).count();
                if count == 0 && group == StatusGroup::Unfinished {
                    continue;
                }
                let active = self.selected == item;
                col = col.push(
                    button(
                        row![
                            iced::widget::horizontal_space().width(Length::Fixed(22.0)),
                            icon(cat.icon(), 13.0).color(theme::text_dim()),
                            text(format!("{} ({})", cat.label(), count)).size(12),
                        ]
                        .spacing(5)
                        .align_y(Alignment::Center)
                        .width(Length::Fill),
                    )
                    .width(Length::Fill)
                    .padding([4, 10])
                    .style(theme::sidebar_item_style(active))
                    .on_press(Message::SelectSidebar(item)),
                );
            }
        }

        container(scrollable(col).width(Length::Fill).style(theme::scrollbar_style))
            .width(Length::Fixed(210.0))
            .height(Length::Fill)
            .style(theme::sidebar_style)
            .into()
    }

    fn count_group(&self, group: StatusGroup) -> usize {
        self.tasks
            .iter()
            .filter(|i| group.matches_status(&i.task.status))
            .count()
    }

    fn view_table(&self) -> Element<'_, Message> {
        let mut visible: Vec<&DownloadItem> = self.tasks.iter()
            .filter(|i| self.selected.matches_task(&i.task, i.is_torrent))
            .collect();

        // Filter per kolom (funnel di header).
        if let Some(col) = self.filter_column {
            let needle = self.filter_text.trim().to_lowercase();
            if !needle.is_empty() {
                visible.retain(|i| match col {
                    0 => {
                        let src = if i.is_torrent { "torrent" } else { "web" };
                        src.contains(&needle)
                    }
                    1 => i.task.filename.to_lowercase().contains(&needle),
                    2 => {
                        let q = if matches!(i.task.status, DownloadStatus::Queued) { "queued" } else { "" };
                        q.contains(&needle)
                    }
                    3 => format_bytes(i.task.total_bytes.unwrap_or(0)).to_lowercase().contains(&needle),
                    4 => format!("{:?}", i.task.status).to_lowercase().contains(&needle),
                    _ => true,
                });
            }
        }

        let funnel = |idx: usize| -> Element<'_, Message> {
            let active = self.filter_column == Some(idx);
            button(icon("\u{e8b0}", 11.0).color(if active { theme::accent_blue() } else { theme::text_dim() }))
                .padding([0, 2])
                .style(theme::toolbar_btn_style(active))
                .on_press(Message::FilterColumn(Some(idx)))
                .into()
        };

        let hdr = |label: &'static str, idx: usize| -> Element<'_, Message> {
            let active = self.sort.map(|(c, _)| c) == Some(idx);
            let arrow = match self.sort {
                Some((c, true)) if c == idx => " \u{2191}",
                Some((c, false)) if c == idx => " \u{2193}",
                _ => "",
            };
            button(
                text(format!("{label}{arrow}"))
                    .size(11)
                    .color(if active { theme::text() } else { theme::text_dim() }),
            )
            .padding([0, 0])
            .style(theme::toolbar_btn_style(false))
            .on_press(Message::SortColumn(idx))
            .into()
        };

        // Sortir baris sesuai kolom yang diklik di header.
        if let Some((col, asc)) = self.sort {
            visible.sort_by(|a, b| {
                let ka = sort_key(a, col);
                let kb = sort_key(b, col);
                if asc { ka.cmp(&kb) } else { kb.cmp(&ka) }
            });
        }

        // Grid vertikal tipis antar kolom (ala tabel Mister DM).
        let vline = || container(iced::widget::horizontal_space())
            .width(Length::Fixed(1.0))
            .height(Length::Fixed(16.0))
            .style(|_t: &Theme| container::Style {
                background: Some(iced::Background::Color(theme::grid_line())),
                ..Default::default()
            });

        let header = container(
            row![
                row![hdr("Source", 0), funnel(0)].spacing(2).align_y(Alignment::Center).width(Length::Fixed(COL_SRC)),
                vline(),
                row![hdr("File Name", 1), funnel(1)].spacing(2).align_y(Alignment::Center).width(Length::Fixed(COL_FILE)),
                vline(),
                row![hdr("Q", 2), funnel(2)].spacing(2).align_y(Alignment::Center).width(Length::Fixed(COL_Q)),
                vline(),
                row![hdr("Size", 3), funnel(3)].spacing(2).align_y(Alignment::Center).width(Length::Fixed(COL_SIZE)),
                vline(),
                row![hdr("Status", 4), funnel(4)].spacing(2).align_y(Alignment::Center).width(Length::Fixed(COL_STATUS)),
                vline(),
                row![hdr("Time left", 5), funnel(5)].spacing(2).align_y(Alignment::Center).width(Length::Fixed(COL_ETA)),
                vline(),
                row![hdr("Transfer rate", 6), funnel(6)].spacing(2).align_y(Alignment::Center).width(Length::Fixed(COL_RATE)),
                vline(),
                row![hdr("Upload speed", 7), funnel(7)].spacing(2).align_y(Alignment::Center).width(Length::Fixed(COL_UP)),
                vline(),
                row![hdr("Peers", 8), funnel(8)].spacing(2).align_y(Alignment::Center).width(Length::Fixed(COL_PEERS)),
                vline(),
                row![hdr("Actions", 9), funnel(9)].spacing(2).align_y(Alignment::Center).width(Length::Fixed(COL_ACT)),
            ]
            .spacing(ROW_SPACING)
            .padding([7, ROW_PAD_X])
            .align_y(Alignment::Center),
        )
        .width(Length::Fixed(TABLE_W))
        .style(theme::header_row_style);

        let filter_bar: Option<Element<'_, Message>> = self.filter_column.map(|_| {
            container(
                row![
                    text("Filter:").size(11).color(theme::text_dim()),
                    text_input("kata kunci...", &self.filter_text)
                        .on_input(Message::FilterTextChanged)
                        .padding([4, 8])
                        .size(11)
                        .width(Length::Fixed(220.0))
                    .style(theme::text_input_style),
                    button(text("Bersihkan").size(11))
                        .padding([3, 8])
                        .on_press(Message::ClearFilter),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .padding([4, ROW_PAD_X])
            .width(Length::Fixed(TABLE_W))
            .style(theme::header_row_style)
            .into()
        });

        let rows: Element<'_, Message> = if visible.is_empty() {
            container(
                column![
                    text("Tidak ada file di kategori ini").size(16),
                    row![
                        text("Klik").size(13).color(theme::text_dim()),
                        icon("\u{e145}", 15.0).color(theme::text_dim()),
                        text("Add URL di toolbar untuk menambah unduhan.").size(13).color(theme::text_dim()),
                    ]
                    .spacing(4)
                    .align_y(Alignment::Center),
                ]
                .spacing(8)
                .align_x(Alignment::Center),
            )
            .width(Length::Fixed(TABLE_W))
            .height(Length::Fixed(120.0))
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .into()
        } else {
            let mut rows_col = column![].spacing(0);
            for (idx, item) in visible.iter().enumerate() {
                rows_col = rows_col.push(self.view_table_row(item, idx % 2 == 1));
            }
            // Baris kosong berselang-seling supaya grid tetap terlihat penuh.
            for extra in 0..14 {
                let alt = (visible.len() + extra) % 2 == 1;
                rows_col = rows_col.push(
                    container(iced::widget::horizontal_space())
                        .width(Length::Fill)
                        .height(Length::Fixed(24.0))
                        .style(theme::row_style(alt)),
                );
            }
            // Kolom anak-anaknya Fill; kunci ukuran setelah semua baris masuk.
            let rows_col = rows_col.width(Length::Fixed(TABLE_W)).height(Length::Shrink);
            scrollable(rows_col)
                .direction(scrollable::Direction::Both {
                    vertical: scrollable::Scrollbar::new().width(6),
                    horizontal: scrollable::Scrollbar::new().width(6),
                })
                .style(theme::scrollbar_style)
                .width(Length::Fixed(TABLE_W))
                .into()
        };

        let mut tbl = column![header].width(Length::Fixed(TABLE_W)).height(Length::Shrink);
        if let Some(fb) = filter_bar { tbl = tbl.push(fb); }
        tbl = tbl.push(rows);

        // Latar tabel: abu gelap; klik kanan di area kosong membuka menu konteks.
        container(
            mouse_area(
                scrollable(tbl)
                    .direction(scrollable::Direction::Horizontal(scrollable::Scrollbar::new().width(6)))
                    .style(theme::scrollbar_style)
                    .width(Length::Fill)
                    .height(Length::Fill),
            )
            .on_right_press(Message::OpenContext(None, self.cursor)),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .style(|_t: &Theme| container::Style {
            background: Some(iced::Background::Color(theme::bg_row_alt())),
            ..Default::default()
        })
        .into()
    }

    fn view_table_row(&self, item: &DownloadItem, alt: bool) -> Element<'_, Message> {
        let task = &item.task;

        // Source badge
        let source_badge: Element<'_, Message> = container(
            text(if item.is_torrent { "Torrent" } else { "Web" }).size(10).color(iced::Color::WHITE)
        )
        .padding([2, 6])
        .style(theme::badge_style(if item.is_torrent { theme::badge_torrent() } else { theme::badge_web() }))
        .into();

        let source_cell: Element<'_, Message> = container(source_badge)
            .width(Length::Fixed(COL_SRC))
            .into();

        // Status pill + progress bar inline
        let (status_str, status_color, status_ic) = match &task.status {
            DownloadStatus::Queued => ("Queued", theme::text_dim(), "\u{e8b5}"),
            DownloadStatus::Probing => ("Connecting", theme::accent_blue(), "\u{e037}"),
            DownloadStatus::Downloading => ("Downloading", theme::accent_blue(), "\u{e037}"),
            DownloadStatus::Paused => ("Paused", theme::accent_amber(), "\u{e034}"),
            DownloadStatus::Completed => ("Complete", theme::accent_green(), "\u{e86c}"),
            DownloadStatus::Failed(_) => ("Failed", theme::accent_red(), "\u{e5cd}"),
        };

        let progress = match task.total_bytes {
            Some(total) if total > 0 => (task.downloaded_bytes as f32 / total as f32).clamp(0.0, 1.0),
            _ => 0.0,
        };

        let status_cell: Element<'_, Message> = if matches!(task.status, DownloadStatus::Downloading | DownloadStatus::Paused) {
            column![
                text(format!("{status_str} {:.0}%", progress * 100.0)).size(11).color(status_color),
                progress_bar(0.0..=1.0, progress)
                    .height(4)
                    .style(theme::progress_bar_style(status_color)),
            ]
            .spacing(3)
            .width(Length::Fixed(COL_STATUS))
            .into()
        } else {
            row![
                icon(status_ic, 13.0).color(status_color),
                text(status_str).size(12).color(status_color),
            ]
            .spacing(4)
            .align_y(Alignment::Center)
            .width(Length::Fixed(COL_STATUS))
            .into()
        };

        // Size
        let size_text = match task.total_bytes {
            Some(total) => format_bytes(total),
            None => "--".into(),
        };

        // Time left: hanya saat mengunduh; status lain dibiarkan kosong.
        let eta = match &task.status {
            DownloadStatus::Downloading => format_eta(task.downloaded_bytes, task.total_bytes, item.speed_bps),
            _ => String::new(),
        };

        // Transfer rate: hanya saat mengunduh.
        let rate = match &task.status {
            DownloadStatus::Downloading => format_speed(item.speed_bps),
            _ => String::new(),
        };

        // Action buttons
        let small = |ic: &'static str, msg: Message| -> Element<'_, Message> {
            button(icon(ic, 14.0))
                .padding([3, 6])
                .style(theme::toolbar_btn_style(false))
                .on_press(msg)
                .into()
        };

        let actions: Element<'_, Message> = match task.status {
            DownloadStatus::Downloading | DownloadStatus::Probing => {
                row![
                    small("\u{e034}", Message::Pause(task.id)),
                    small("\u{e872}", Message::Remove(task.id)),
                ]
                .spacing(2)
                .width(Length::Fixed(COL_ACT))
                .into()
            }
            DownloadStatus::Paused | DownloadStatus::Failed(_) => {
                row![
                    small("\u{e037}", Message::Resume(task.id)),
                    small("\u{e872}", Message::Remove(task.id)),
                ]
                .spacing(2)
                .width(Length::Fixed(COL_ACT))
                .into()
            }
            DownloadStatus::Completed => {
                row![
                    small("\u{e2c8}", Message::OpenFolder(task.destination.clone())),
                    small("\u{e872}", Message::Remove(task.id)),
                ]
                .spacing(2)
                .width(Length::Fixed(COL_ACT))
                .into()
            }
            _ => iced::widget::horizontal_space().into(),
        };

        let file_icon = match &task.status {
            DownloadStatus::Completed => "\u{e86c}",
            _ => "\u{e24d}",
        };

        let queue_cell: Element<'_, Message> = match task.status {
            DownloadStatus::Queued => text("1").size(12).color(theme::text_dim()).into(),
            _ => text("").size(12).into(),
        };

        let upload = if item.is_torrent && item.upload_bps > 0 {
            format_speed(item.upload_bps)
        } else {
            String::new()
        };
        let peers = if item.is_torrent && item.peers > 0 {
            item.peers.to_string()
        } else {
            String::new()
        };

        let vline = || container(iced::widget::horizontal_space())
            .width(Length::Fixed(1.0))
            .height(Length::Fixed(20.0))
            .style(|_t: &Theme| container::Style {
                background: Some(iced::Background::Color(theme::grid_line())),
                ..Default::default()
            });

        let row_content = row![
            source_cell,
            vline(),
            row![
                icon(file_icon, 15.0).color(theme::text_dim()),
                text(truncate_text(&task.filename, 60)).size(13),
            ]
            .spacing(6)
            .align_y(Alignment::Center)
            .width(Length::Fixed(COL_FILE)),
            vline(),
            container(queue_cell).width(Length::Fixed(COL_Q)),
            vline(),
            text(size_text).size(12).width(Length::Fixed(COL_SIZE)),
            vline(),
            status_cell,
            vline(),
            text(eta).size(12).color(theme::text_dim()).width(Length::Fixed(COL_ETA)),
            vline(),
            text(rate).size(12).width(Length::Fixed(COL_RATE)),
            vline(),
            text(upload).size(12).color(theme::text_dim()).width(Length::Fixed(COL_UP)),
            vline(),
            text(peers).size(12).color(theme::text_dim()).width(Length::Fixed(COL_PEERS)),
            vline(),
            actions,
        ]
        .spacing(ROW_SPACING)
        .padding([7, ROW_PAD_X])
        .align_y(Alignment::Center);

        let selected = self.selected_task == Some(task.id) || self.multi_select.contains(&task.id);

        mouse_area(
            button(
                container(row_content)
                    .width(Length::Fill)
                    .padding([0, 0]),
            )
            .padding(0)
            .width(Length::Fixed(TABLE_W))
            .style(theme::row_button_style(selected, alt))
            .on_press(Message::SelectTask(task.id)),
        )
        .on_right_press(Message::OpenContext(Some(task.id), self.cursor))
        .into()
    }

    fn view_context_menu(&self) -> Element<'_, Message> {
        let (target, pos) = self.context_menu.expect("menu aktif saat view dipanggil");
        let items: Vec<(&'static str, ContextAction, bool)> = match target {
            Some(id) => {
                let status = self
                    .tasks
                    .iter()
                    .find(|i| i.task.id == id)
                    .map(|i| i.task.status.clone());
                let mut v = vec![
                    ("Details", ContextAction::Details, true),
                    (
                        "Open",
                        ContextAction::OpenFile,
                        matches!(status, Some(DownloadStatus::Completed)),
                    ),
                    ("Open Folder", ContextAction::OpenFolder, true),
                ];
                match &status {
                    Some(DownloadStatus::Downloading) | Some(DownloadStatus::Probing) => {
                        v.push(("Pause", ContextAction::Pause, true));
                    }
                    Some(DownloadStatus::Paused)
                    | Some(DownloadStatus::Failed(_))
                    | Some(DownloadStatus::Queued) => {
                        v.push(("Resume", ContextAction::Resume, true));
                    }
                    _ => {}
                }
                v.push(("Redownload", ContextAction::Redownload, true));
                if matches!(
                    status,
                    Some(DownloadStatus::Completed)
                        | Some(DownloadStatus::Queued)
                        | Some(DownloadStatus::Paused)
                        | Some(DownloadStatus::Failed(_))
                ) {
                    v.push(("Rename / Move...", ContextAction::Rename, true));
                }
                v.push(("Copy URL", ContextAction::CopyUrl, true));
                v.push(("Remove", ContextAction::Remove, true));
                v
            }
            None => vec![
                ("Add URL...", ContextAction::AddUrl, true),
                (
                    "Clear Filter",
                    ContextAction::ClearFilter,
                    self.filter_column.is_some(),
                ),
            ],
        };

        let mut menu = column![].spacing(1).padding([6, 0]);
        for (label, act, enabled) in items {
            let mut b = button(
                container(text(label).size(12).color(if enabled { theme::text() } else { theme::text_dim() }))
                    .width(Length::Fill)
                    .padding([0, 2]),
            )
            .padding([7, 12])
            .width(Length::Fill)
            .style(theme::menu_item_style());
            if enabled {
                b = b.on_press(Message::ContextAction(act, target));
            }
            menu = menu.push(b);
        }
        let panel = container(menu)
            .width(Length::Fixed(190.0))
            .style(theme::menu_panel_style());

        // Geser menu ke posisi kursor lewat padding kontainer full-window.
        container(panel)
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(iced::Padding {
                top: pos.y + 4.0,
                right: 0.0,
                bottom: 0.0,
                left: pos.x + 4.0,
            })
            .into()
    }

    fn view_statusbar(&self) -> Element<'_, Message> {
        let total = self.tasks.len();
        let active = self.active_count();
        let speed = self.total_speed();

        container(
            row![
                text(format!("{total} download(s)")).size(12).color(theme::text_dim()),
                if let Some(sel) = self.selected_task {
                    if let Some(it) = self.tasks.iter().find(|i| i.task.id == sel) {
                        text(format!("  \u{2022}  {}", truncate_text(&it.task.filename, 40)))
                            .size(11)
                            .color(theme::accent_blue())
                    } else {
                        text("").size(11)
                    }
                } else {
                    text("").size(11)
                },
                {
                    let toast: Element<'_, Message> = match &self.status_message {
                        Some((msg, at))
                            if at.elapsed() < std::time::Duration::from_secs(8) =>
                        {
                            text(format!("  \u{2022}  {msg}"))
                                .size(11)
                                .color(theme::accent_green())
                                .into()
                        }
                        _ => text("").size(11).into(),
                    };
                    toast
                },
                iced::widget::horizontal_space(),
                if active > 0 {
                    text(format!("{active} aktif  \u{2022}  {}", format_speed(speed)))
                        .size(12)
                        .color(theme::accent_blue())
                } else {
                    text("Idle").size(12).color(theme::text_dim())
                },
            ]
            .padding([5, 12])
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .style(theme::statusbar_style)
        .into()
    }
}

