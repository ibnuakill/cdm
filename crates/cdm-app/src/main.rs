#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod autostart;
mod disk;
mod format;
mod ipc;
mod nmhost;
mod options;
mod preview;
mod scheduler;
mod theme;

use cdm_core::store::{default_state_path, load_config_sync, load_tasks, save_config_sync, save_tasks, AppConfig};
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
    button, checkbox, column, container, horizontal_rule, pick_list, progress_bar, row,
    scrollable, text, text_input,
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
        .theme(|_| Theme::TokyoNight)
        .font(include_bytes!("../assets/MaterialIcons-Regular.ttf").as_slice())
        .window_size((1050.0, 640.0))
        .subscription(CdmApp::subscription)
        .run_with(CdmApp::new)
}

fn autostart_flag(cfg: &AppConfig) -> bool {
    cfg.autostart.unwrap_or(true)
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
const COL_SRC: f32 = 78.0;
const COL_Q: f32 = 46.0;
const COL_SIZE: f32 = 92.0;
const COL_STATUS: f32 = 116.0;
const COL_ETA: f32 = 78.0;
const COL_RATE: f32 = 96.0;
const COL_UP: f32 = 96.0;
const COL_PEERS: f32 = 56.0;
const COL_ACT: f32 = 96.0;
const ROW_PAD_X: u16 = 10;
const ROW_SPACING: f32 = 8.0;

fn icon(cp: &'static str, size: f32) -> iced::widget::Text<'static> {
    text(cp).size(size).font(iced::Font::with_name(ICON_FONT))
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
}

#[derive(Debug, Clone)]
struct InfoProbeOutcome {
    url: String,
    result: Result<ProbeResult, String>,
}

#[derive(Debug, Clone)]
struct DeleteConfirm {
    id: Uuid,
    name: String,
    path: PathBuf,
    has_file: bool,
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
    show_sidebar: bool,
    /// Saat diciutkan: hanya header "All Downloads" yang tampil.
    collapsed: bool,
    /// Grup sidebar yang sedang terbuka (chevron turun).
    expanded: std::collections::HashSet<StatusGroup>,
    queue_running: bool,
    queue_interval: u32,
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
    TorrentsAdded(Vec<(Uuid, String, u64)>),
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
    PreviewLoaded(Option<preview::PreviewState>),
    Tick,
    ClearFilter,
    SelectTask(Uuid),
    Pause(Uuid),
    Resume(Uuid),
    Remove(Uuid),
    StopAll,
    ClearCompleted,
    OpenFolder(PathBuf),
    SelectSidebar(SidebarItem),
    SelectSpeedLimit(SpeedLimitOption),
    EngineEvent(DownloadEvent),
    ActionFailed(String),
    ToggleMenu(MenuKind),
    ToggleAbout,
    Reload,
    Exit,
    InfoUrlChanged(String),
    InfoUrlSubmit,
    InfoFilenameChanged(String),
    InfoDirChanged(String),
    InfoCategoryChanged(FileCategory),
    InfoRememberToggled(bool),
    InfoDescriptionChanged(String),
    InfoPickFolder,
    InfoProbe(InfoProbeOutcome),
    InfoStart,
    InfoLater,
    InfoCancel,
    ToggleAutostart(bool),
    DeleteHistoryOnly(Uuid),
    DeleteWithFile(Uuid),
    DeleteCancel,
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
        (
            Self {
                manager: Arc::new(DownloadManager::new(EngineConfig::default())),
                torrents: torrents_arc,
                state_path,
                config: config.clone(),
                info: None,
                delete_confirm: None,
                tasks: Vec::new(),
                selected: SidebarItem { group: StatusGroup::All, cat: FileCategory::All },
                speed_limit: SpeedLimitOption::Unlimited,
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
                show_sidebar: true,
                collapsed: false,
                expanded: StatusGroup::ALL.iter().copied().collect(),
                queue_running: true,
                queue_interval: 5,
            },
            Task::perform(
                async move { load_tasks(&load_path).await.unwrap_or_default() },
                Message::TasksLoaded,
            ),
        )
    }

    /// Buka dialog "Download File Info" dan langsung probe URL-nya.
    fn open_info_dialog(&mut self, url: String, custom_filename: Option<String>) -> Task<Message> {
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
            filename_touched,
        });
        self.start_info_probe(url)
    }

    fn start_info_probe(&mut self, url: String) -> Task<Message> {
        if let Some(d) = self.info.as_mut() {
            d.probing = true;
            d.error = None;
        }
        let probe_url = url.clone();
        Task::perform(
            async move {
                let client = reqwest::Client::builder()
                    .timeout(std::time::Duration::from_secs(20))
                    .build()
                    .map_err(|e| e.to_string())?;
                let res = cdm_core::probe::probe_url(&client, &probe_url)
                    .await
                    .map_err(|e| e.to_string());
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

    fn enqueue_download(&mut self, url: String, custom_filename: Option<String>) -> Task<Message> {
        let save_dir = self.save_dir_input.trim().to_string();
        self.enqueue_download_to(url, custom_filename, save_dir, None)
    }

    fn enqueue_download_to(
        &mut self,
        url: String,
        custom_filename: Option<String>,
        save_dir: String,
        description: Option<String>,
    ) -> Task<Message> {
        let filename = custom_filename
            .map(|f| sanitize_filename(&f))
            .filter(|f| !f.is_empty())
            .unwrap_or_else(|| infer_filename_from_url(&url));
        let dest = PathBuf::from(save_dir.trim()).join(&filename);
        let mut task = DownloadTask::new(url.clone(), filename, dest);
        task.save_dir = Some(save_dir.clone());
        task.description = description;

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
    ) -> Task<Message> {
        let filename = custom_filename
            .map(|f| sanitize_filename(&f))
            .filter(|f| !f.is_empty())
            .unwrap_or_else(|| infer_filename_from_url(&url));
        let dest = PathBuf::from(save_dir.trim()).join(&filename);
        let mut task = DownloadTask::new(url, filename, dest);
        task.save_dir = Some(save_dir);
        task.description = description;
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
        Subscription::batch([engine_sub, ipc_sub, torrent_sub, tick_sub])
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
                self.open_info_dialog(req.url, req.filename)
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
            Message::TorrentsAdded(_) => Task::none(),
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
                let target = self.selected_task.or_else(|| {
                    self.tasks
                        .iter()
                        .find(|i| self.selected.matches_task(&i.task, i.is_torrent))
                        .map(|i| i.task.id)
                });
                if let Some(id) = target {
                    return self.update(Message::Remove(id));
                }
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
                self.delete_confirm = Some(DeleteConfirm {
                    id: Uuid::nil(),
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
                self.selected_task = if self.selected_task == Some(id) { None } else { Some(id) };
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
                self.options.category_dirs = self
                    .config
                    .category_dirs
                    .iter()
                    .map(|(k, v)| (k.clone(), v.clone()))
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
            Message::PreviewLoaded(state) => {
                if let Some(st) = state {
                    self.preview = st;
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
                            if !d.filename_touched && !probe.filename.is_empty() {
                                d.filename = probe.filename;
                            }
                        }
                        Err(err) => { d.error = Some(err); }
                    }
                }
                Task::none()
            }
            Message::InfoStart => {
                let Some(d) = self.info.clone() else { return Task::none(); };
                let url = if d.probed_url.trim().is_empty() { d.url.trim().to_string() } else { d.probed_url.clone() };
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
                self.enqueue_download_to(url, Some(filename), save_dir, desc)
            }
            Message::InfoLater => {
                let Some(d) = self.info.clone() else { return Task::none(); };
                let url = if d.probed_url.trim().is_empty() { d.url.trim().to_string() } else { d.probed_url.clone() };
                if url.is_empty() { return Task::none(); }
                let filename = sanitize_filename(&d.filename);
                let filename = if filename.is_empty() { infer_filename_from_url(&url) } else { filename };
                let save_dir = d.save_dir.trim().to_string();
                self.info = None;
                let desc = if d.description.trim().is_empty() { None } else { Some(d.description.trim().to_string()) };
                self.enqueue_download_to_queued(url, Some(filename), save_dir, desc)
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
                let path = item.task.destination.clone();
                let has_file = path.exists() || item.task.part_path().exists();
                self.delete_confirm = Some(DeleteConfirm {
                    id,
                    name: item.task.filename.clone(),
                    path,
                    has_file,
                });
                Task::none()
            }
            Message::DeleteHistoryOnly(id) => {
                if id == Uuid::nil() {
                    self.tasks.retain(|i| !matches!(i.task.status, DownloadStatus::Completed));
                } else {
                    self.tasks.retain(|i| i.task.id != id);
                }
                self.delete_confirm = None;
                self.persist_tasks()
            }
            Message::DeleteWithFile(id) if id == Uuid::nil() => {
                let targets: Vec<(PathBuf, PathBuf)> = self
                    .tasks
                    .iter()
                    .filter(|i| matches!(i.task.status, DownloadStatus::Completed))
                    .map(|i| (i.task.destination.clone(), i.task.part_path()))
                    .collect();
                self.tasks.retain(|i| !matches!(i.task.status, DownloadStatus::Completed));
                self.delete_confirm = None;
                let persist = self.persist_tasks();
                let remove = Task::perform(
                    async move {
                        let mut errs: Vec<String> = Vec::new();
                        for (dest, part) in targets {
                            for p in [part, dest] {
                                if p.exists() {
                                    if let Err(e) = tokio::fs::remove_file(&p).await {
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
            Message::DeleteWithFile(id) => {
                let Some(item) = self.tasks.iter().find(|i| i.task.id == id) else {
                    self.delete_confirm = None;
                    return Task::none();
                };
                let dest = item.task.destination.clone();
                let part = item.task.part_path();
                let was_torrent = item.is_torrent;
                let manager = Arc::clone(&self.manager);
                let torrents = Arc::clone(&self.torrents);
                self.tasks.retain(|i| i.task.id != id);
                self.delete_confirm = None;
                let persist = self.persist_tasks();
                let remove = Task::perform(
                    async move {
                        if was_torrent {
                            let _ = torrents.remove(id, true).await;
                        } else {
                            let _ = manager.pause(id).await;
                        }
                        let mut errs: Vec<String> = Vec::new();
                        for p in [part, dest] {
                            if p.exists() {
                                if let Err(e) = tokio::fs::remove_file(&p).await {
                                    errs.push(format!("{}: {e}", p.display()));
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
            Message::ClearCompleted => {
                let has_file = self
                    .tasks
                    .iter()
                    .any(|i| matches!(i.task.status, DownloadStatus::Completed) && i.task.destination.exists());
                if has_file {
                    self.delete_confirm = Some(DeleteConfirm {
                        id: Uuid::nil(),
                        name: format!("{} file selesai", self.tasks.iter().filter(|i| matches!(i.task.status, DownloadStatus::Completed)).count()),
                        path: PathBuf::new(),
                        has_file: true,
                    });
                    Task::none()
                } else {
                    self.tasks.retain(|i| !matches!(i.task.status, DownloadStatus::Completed));
                    self.persist_tasks()
                }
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
            options::OptionsMessage::CategoryDirChanged(cat, dir) => {
                if let Some(slot) = self.options.category_dirs.iter_mut().find(|(c, _)| *c == cat) {
                    slot.1 = dir;
                }
                Task::none()
            }
            options::OptionsMessage::Save => {
                let maxc: usize = self.options.max_concurrent.trim().parse().unwrap_or(3).max(1);
                self.config.max_concurrent = Some(maxc);
                let kbps: u64 = self.options.speed_limit.trim().parse().unwrap_or(0);
                let limit = if kbps == 0 { SpeedLimitOption::Unlimited } else { SpeedLimitOption::Kb512 };
                self.speed_limit = limit;
                if kbps == 0 {
                    self.manager.set_speed_limit(None);
                } else {
                    self.manager.set_speed_limit(Some(kbps * 1024));
                }
                self.config.torrent_port = self.options.torrent_port.trim().parse().ok();
                for (cat, dir) in &self.options.category_dirs {
                    if !dir.trim().is_empty() {
                        self.config.category_dirs.insert(cat.clone(), dir.clone());
                    }
                }
                save_config_sync(&self.config);
                self.options.open = false;
                Task::none()
            }
            options::OptionsMessage::Open => { self.options.open = true; Task::none() }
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

    /// Dipanggil tiap detik: cek jadwal scheduler.
    fn on_tick(&mut self) -> Task<Message> {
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
        let mut out = Task::none();
        for (_id, action) in fired {
            if action == "start" {
                out = Task::batch([out, self.update(Message::StartQueue)]);
            } else {
                out = Task::batch([out, self.update(Message::StopQueue)]);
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
                }
            }
            DownloadEvent::Failed { id, error } => {
                if let Some(item) = self.tasks.iter_mut().find(|i| i.task.id == id) {
                    item.task.status = DownloadStatus::Failed(error);
                    item.speed_bps = 0;
                }
            }
        }
    }

    fn count_in_sidebar(&self, item: SidebarItem) -> usize {
        self.tasks.iter().filter(|i| item.matches_task(&i.task, i.is_torrent)).count()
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

        let mut root = column![menubar, toolbar];
        if let Some(bar) = add_bar { root = root.push(bar); }
        if let Some(bar) = torrent_bar { root = root.push(bar); }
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
                        iced::Color::WHITE
                    } else {
                        theme::TEXT_DIM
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
            MenuKind::Downloads => vec![
                ("Resume All", Message::ResumeAll),
                ("Stop Selected", Message::StopSelected),
                ("Delete Selected", Message::DeleteSelected),
                ("Delete Completed", Message::DeleteCompleted),
                ("Delete Missing", Message::DeleteCompletedFiles),
                ("Preview", Message::Preview),
            ],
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
                    container(text(label).size(12).color(iced::Color::WHITE))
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
                .color(theme::TEXT_DIM)
                .into()
        } else {
            text(c.path.display().to_string())
                .size(11)
                .color(theme::TEXT_DIM)
                .into()
        };

        let warn: Element<'_, Message> = if c.has_file {
            text("Pilih \"Hapus dengan file\" untuk ikut membuang file di disk. Tindakan ini tidak bisa dibatalkan.")
                .size(11)
                .color(theme::TEXT_DIM)
                .into()
        } else {
            text("File tidak ditemukan di disk; hanya entri daftar yang dihapus.")
                .size(11)
                .color(theme::TEXT_DIM)
                .into()
        };

        let body = column![
            row![
                icon("\u{e872}", 18.0).color(theme::ACCENT_RED),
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
                    .on_press(Message::DeleteHistoryOnly(c.id)),
                if c.has_file {
                    button(text("Hapus dengan File").size(12))
                        .padding([6, 14])
                        .style(theme::danger_btn_style())
                        .on_press(Message::DeleteWithFile(c.id))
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

        let label = |s: &'static str| text(s).size(11).color(theme::TEXT_DIM);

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
                .size(12),
            row![
                column![
                    label("Category"),
                    pick_list(&CATEGORIES[..], Some(d.category), Message::InfoCategoryChanged)
                        .text_size(12)
                        .padding([4, 8])
                        .width(Length::Fill),
                ]
                .spacing(3)
                .width(Length::Fill),
                column![
                    label("Save to"),
                    text_input("Folder", &d.save_dir)
                        .on_input(Message::InfoDirChanged)
                        .padding([6, 8])
                        .size(12)
                        .width(Length::Fill),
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
                .size(12),
            checkbox("Remember this path for this category", d.remember)
                .on_toggle(Message::InfoRememberToggled)
                .size(14)
                .text_size(11),
            label("Description"),
            text_input("(opsional)", &d.description)
                .on_input(Message::InfoDescriptionChanged)
                .padding([6, 8])
                .size(12),
            label("Server"),
            text(format!(
                "{}  {}",
                if d.supports_range { "Multi-koneksi" } else { "Single-koneksi" },
                if d.probing { "• memeriksa..." } else { "" }
            ))
            .size(11)
            .color(theme::TEXT_DIM),
        ]
        .spacing(6)
        .width(Length::FillPortion(3));

        let preview = column![
            icon("\u{e24d}", 44.0).color(theme::TEXT_DIM),
            text(size_text).size(13),
            text(free_text).size(11).color(theme::TEXT_DIM),
            button(text("Preview").size(11))
                .padding([5, 12])
                .style(theme::toolbar_btn_style(false)),
        ]
        .spacing(6)
        .align_x(Alignment::Center)
        .width(Length::FillPortion(1));

        let error: Option<Element<'_, Message>> = d.error.as_ref().map(|err| {
            container(text(format!("Error: {err}")).size(11).color(theme::ACCENT_RED))
                .padding([4, 8])
                .width(Length::Fill)
                .style(theme::error_style)
                .into()
        });

        let mut body = column![
            row![
                icon("\u{f090}", 18.0).color(theme::ACCENT_BLUE),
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
                    .on_press(Message::InfoLater),
                button(text("Start Download").size(12))
                    .padding([6, 14])
                    .on_press(Message::InfoStart),
                button(text("Cancel").size(12))
                    .padding([6, 12])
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
                    icon("\u{f090}", 22.0).color(theme::ACCENT_BLUE),
                    text("Central Download Manager").size(16),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
                text("Versi 0.1.0").size(12).color(theme::TEXT_DIM),
                horizontal_rule(1),
                text("Download manager ringan dengan multi-koneksi, resume, dan antrean.")
                    .size(12)
                    .color(theme::TEXT_DIM),
                text("Rust + iced 0.13  \u{2022}  Tokio  \u{2022}  Reqwest").size(12).color(theme::TEXT_DIM),
                checkbox("Jalankan otomatis saat Windows menyala", self.autostart)
                    .on_toggle(Message::ToggleAutostart)
                    .size(14)
                    .text_size(12),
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

    fn view_toolbar(&self) -> Element<'_, Message> {
        fn btn<'a>(ic: &'static str, label: &'a str, msg: Option<Message>) -> iced::widget::Button<'a, Message> {
            let mut b = button(
                column![
                    icon(ic, 19.0),
                    text(label.to_string()).size(9),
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

        let sep = || container(horizontal_rule(1))
            .height(Length::Fixed(34.0))
            .width(Length::Fixed(1.0))
            .style(|_theme: &Theme| container::Style {
                background: Some(iced::Background::Color(theme::BORDER_SUBTLE)),
                ..Default::default()
            });

        let has_active = self.tasks.iter().any(|i| matches!(i.task.status,
            DownloadStatus::Downloading | DownloadStatus::Probing | DownloadStatus::Queued));
        let has_paused = self.tasks.iter().any(|i| matches!(i.task.status,
            DownloadStatus::Paused | DownloadStatus::Failed(_)));
        let has_completed = self.tasks.iter().any(|i| matches!(i.task.status, DownloadStatus::Completed));
        let has_selected = self.tasks.iter().any(|i| self.selected.matches_task(&i.task, i.is_torrent));

        let mut items = row![
            btn("\u{e145}", "Add URL", Some(Message::ToggleAddBar)),
            btn("\u{e896}", "Add Torrent", Some(Message::ToggleAddTorrent)),
            sep(),
            btn("\u{e037}", "Resume", if has_paused { Some(Message::ResumeAll) } else { None }),
            btn("\u{e034}", "Stop", if has_active { Some(Message::StopSelected) } else { None }),
            btn("\u{e034}", "Stop All", if has_active { Some(Message::StopAll) } else { None }),
            sep(),
            btn("\u{e872}", "Delete", if has_selected { Some(Message::DeleteSelected) } else { None }),
            btn("\u{e872}", "Delete Completed", if has_completed { Some(Message::DeleteCompleted) } else { None }),
            btn("\u{e5cd}", "Delete Missing", if has_completed { Some(Message::DeleteCompletedFiles) } else { None }),
            sep(),
            btn("\u{f013}", "Options", Some(Message::ShowOptions)),
            btn("\u{e8b5}", "Scheduler", Some(Message::SchedulerMessage(scheduler::SchedulerMessage::Open))),
            btn("\u{e037}", "Start Queue", Some(Message::StartQueue)),
            btn("\u{e034}", "Stop Queue", Some(Message::StopQueue)),
            btn("\u{e24d}", "Preview", Some(Message::Preview)),
            sep(),
            container(
                column![
                    text("Speed Limit").size(9).color(theme::TEXT_DIM),
                    pick_list(&SpeedLimitOption::ALL[..], Some(self.speed_limit), Message::SelectSpeedLimit)
                        .text_size(11)
                        .padding([3, 6]),
                ]
                .spacing(2)
                .width(Length::Fixed(104.0)),
            )
            .padding([0, 6]),
        ]
        .spacing(0)
        .align_y(Alignment::Center);

        // Preview button harus membuka dialog, bukan menutup: perbaiki di sini.
        items = items;

        let toolbar_scroll = scrollable(items)
            .direction(scrollable::Direction::Horizontal(scrollable::Scrollbar::new().width(3)));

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
                    .width(Length::FillPortion(4)),
                text_input("Folder simpan", &self.save_dir_input)
                    .on_input(Message::SaveDirChanged)
                    .padding(8)
                    .width(Length::FillPortion(2)),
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
                text("\u{e896}").size(16.0).color(theme::TEXT_DIM),
                text_input("magnet:?xt=... atau URL .torrent", &self.torrent_input)
                    .on_input(Message::TorrentInputChanged)
                    .on_submit(Message::AddTorrent)
                    .padding(8)
                    .width(Length::Fill),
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
                    text("Categories").size(11).color(theme::TEXT_DIM),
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
                        icon("\u{e5cf}", 14.0).color(theme::TEXT_DIM),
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
            return container(scrollable(col).width(Length::Fill))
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
                    button(icon(chevron, 14.0).color(theme::TEXT_DIM))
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
                            icon(cat.icon(), 13.0).color(theme::TEXT_DIM),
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

        container(scrollable(col).width(Length::Fill))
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
            button(icon("\u{e8b0}", 11.0).color(if active { theme::ACCENT_BLUE } else { theme::TEXT_DIM }))
                .padding([0, 2])
                .style(theme::toolbar_btn_style(active))
                .on_press(Message::FilterColumn(Some(idx)))
                .into()
        };

        let hdr = |label: &'static str| text(label).size(11).color(theme::TEXT_DIM);

        let header = container(
            row![
                row![hdr("Source"), funnel(0)].spacing(2).align_y(Alignment::Center).width(Length::Fixed(COL_SRC)),
                row![hdr("File Name"), funnel(1)].spacing(2).align_y(Alignment::Center).width(Length::Fill),
                row![hdr("Q"), funnel(2)].spacing(2).align_y(Alignment::Center).width(Length::Fixed(COL_Q)),
                row![hdr("Size"), funnel(3)].spacing(2).align_y(Alignment::Center).width(Length::Fixed(COL_SIZE)),
                row![hdr("Status"), funnel(4)].spacing(2).align_y(Alignment::Center).width(Length::Fixed(COL_STATUS)),
                row![hdr("Time left"), funnel(5)].spacing(2).align_y(Alignment::Center).width(Length::Fixed(COL_ETA)),
                row![hdr("Transfer rate"), funnel(6)].spacing(2).align_y(Alignment::Center).width(Length::Fixed(COL_RATE)),
                row![hdr("Upload speed"), funnel(7)].spacing(2).align_y(Alignment::Center).width(Length::Fixed(COL_UP)),
                row![hdr("Peers"), funnel(8)].spacing(2).align_y(Alignment::Center).width(Length::Fixed(COL_PEERS)),
                row![hdr("Actions"), funnel(9)].spacing(2).align_y(Alignment::Center).width(Length::Fixed(COL_ACT)),
            ]
            .spacing(ROW_SPACING)
            .padding([7, ROW_PAD_X])
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .style(theme::header_row_style);

        let filter_bar: Option<Element<'_, Message>> = self.filter_column.map(|_| {
            container(
                row![
                    text("Filter:").size(11).color(theme::TEXT_DIM),
                    text_input("kata kunci...", &self.filter_text)
                        .on_input(Message::FilterTextChanged)
                        .padding([4, 8])
                        .size(11)
                        .width(Length::Fixed(220.0)),
                    button(text("Bersihkan").size(11))
                        .padding([3, 8])
                        .on_press(Message::ClearFilter),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .padding([4, ROW_PAD_X])
            .width(Length::Fill)
            .style(theme::header_row_style)
            .into()
        });

        let rows: Element<'_, Message> = if visible.is_empty() {
            container(
                column![
                    text("Tidak ada file di kategori ini").size(16),
                    row![
                        text("Klik").size(13).color(theme::TEXT_DIM),
                        icon("\u{e145}", 15.0).color(theme::TEXT_DIM),
                        text("Add URL di toolbar untuk menambah unduhan.").size(13).color(theme::TEXT_DIM),
                    ]
                    .spacing(4)
                    .align_y(Alignment::Center),
                ]
                .spacing(8)
                .align_x(Alignment::Center),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .center_x(Length::Fill)
            .center_y(Length::Fill)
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
            scrollable(rows_col)
                .direction(scrollable::Direction::Both {
                    vertical: scrollable::Scrollbar::new().width(6),
                    horizontal: scrollable::Scrollbar::new().width(6),
                })
                .width(Length::Fill)
                .into()
        };

        let mut tbl = column![header];
        if let Some(fb) = filter_bar { tbl = tbl.push(fb); }
        tbl = tbl.push(rows);

        scrollable(tbl)
            .direction(scrollable::Direction::Horizontal(scrollable::Scrollbar::new().width(6)))
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }

    fn view_table_row(&self, item: &DownloadItem, alt: bool) -> Element<'_, Message> {
        let task = &item.task;

        // Source badge
        let source_badge: Element<'_, Message> = container(
            text(if item.is_torrent { "Torrent" } else { "Web" }).size(10).color(iced::Color::WHITE),
        )
        .padding([2, 6])
        .style(theme::badge_style(if item.is_torrent { theme::BADGE_TORRENT } else { theme::BADGE_WEB }))
        .into();

        let source_cell: Element<'_, Message> = container(source_badge)
            .width(Length::Fixed(COL_SRC))
            .into();

        // Status pill + progress bar inline
        let (status_str, status_color, status_ic) = match &task.status {
            DownloadStatus::Queued => ("Queued", theme::TEXT_DIM, "\u{e8b5}"),
            DownloadStatus::Probing => ("Connecting", theme::ACCENT_BLUE, "\u{e037}"),
            DownloadStatus::Downloading => ("Downloading", theme::ACCENT_BLUE, "\u{e037}"),
            DownloadStatus::Paused => ("Paused", theme::ACCENT_AMBER, "\u{e034}"),
            DownloadStatus::Completed => ("Complete", theme::ACCENT_GREEN, "\u{e86c}"),
            DownloadStatus::Failed(_) => ("Failed", theme::ACCENT_RED, "\u{e5cd}"),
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
            DownloadStatus::Queued => text("1").size(12).color(theme::TEXT_DIM).into(),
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

        let row_content = row![
            source_cell,
            row![
                icon(file_icon, 15.0).color(theme::TEXT_DIM),
                text(truncate_text(&task.filename, 60)).size(13),
            ]
            .spacing(6)
            .align_y(Alignment::Center)
            .width(Length::Fill),
            container(queue_cell).width(Length::Fixed(COL_Q)),
            text(size_text).size(12).width(Length::Fixed(COL_SIZE)),
            status_cell,
            text(eta).size(12).color(theme::TEXT_DIM).width(Length::Fixed(COL_ETA)),
            text(rate).size(12).width(Length::Fixed(COL_RATE)),
            text(upload).size(12).color(theme::TEXT_DIM).width(Length::Fixed(COL_UP)),
            text(peers).size(12).color(theme::TEXT_DIM).width(Length::Fixed(COL_PEERS)),
            actions,
        ]
        .spacing(ROW_SPACING)
        .padding([7, ROW_PAD_X])
        .align_y(Alignment::Center);

        let selected = self.selected_task == Some(task.id);

        button(
            container(row_content)
                .width(Length::Fill)
                .padding([0, 0]),
        )
        .padding(0)
        .width(Length::Fill)
        .style(move |_t: &Theme, status: button::Status| {
            let bg = if selected {
                theme::BG_ROW_SELECTED
            } else if matches!(status, button::Status::Hovered) {
                iced::Color::from_rgba(1.0, 1.0, 1.0, 0.04)
            } else if alt {
                theme::BG_ROW_ALT
            } else {
                theme::BG_ROW
            };
            button::Style {
                background: Some(iced::Background::Color(bg)),
                text_color: iced::Color::WHITE,
                border: iced::Border::default(),
                ..Default::default()
            }
        })
        .on_press(Message::SelectTask(task.id))
        .into()
    }

    fn view_statusbar(&self) -> Element<'_, Message> {
        let total = self.tasks.len();
        let active = self.active_count();
        let speed = self.total_speed();

        container(
            row![
                text(format!("{total} download(s)")).size(12).color(theme::TEXT_DIM),
                if let Some(sel) = self.selected_task {
                    if let Some(it) = self.tasks.iter().find(|i| i.task.id == sel) {
                        text(format!("  \u{2022}  {}", truncate_text(&it.task.filename, 40)))
                            .size(11)
                            .color(theme::ACCENT_BLUE)
                    } else {
                        text("").size(11)
                    }
                } else {
                    text("").size(11)
                },
                iced::widget::horizontal_space(),
                if active > 0 {
                    text(format!("{active} aktif  \u{2022}  {}", format_speed(speed)))
                        .size(12)
                        .color(theme::ACCENT_BLUE)
                } else {
                    text("Idle").size(12).color(theme::TEXT_DIM)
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

