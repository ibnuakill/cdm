#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod disk;
mod format;
mod ipc;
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
    iced::application("Central Download Manager", CdmApp::update, CdmApp::view)
        .theme(|_| Theme::TokyoNight)
        .font(include_bytes!("../assets/MaterialIcons-Regular.ttf").as_slice())
        .window_size((1050.0, 640.0))
        .subscription(CdmApp::subscription)
        .run_with(CdmApp::new)
}

const ICON_FONT: &str = "Material Icons";
const MENU_W: f32 = 84.0;
const MENUBAR_PAD_X: u16 = 6;

// Kolom tabel: dipakai header DAN row supaya sejajar.
const COL_SRC: f32 = 56.0;
const COL_SIZE: f32 = 92.0;
const COL_STATUS: f32 = 116.0;
const COL_ETA: f32 = 78.0;
const COL_RATE: f32 = 96.0;
const COL_ACT: f32 = 132.0;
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
    Other,
}

impl FileCategory {
    const ALL: [Self; 7] = [
        Self::All, Self::Compressed, Self::Documents,
        Self::Music, Self::Programs, Self::Video, Self::Other,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::All => "All Downloads",
            Self::Compressed => "Compressed",
            Self::Documents => "Documents",
            Self::Music => "Music",
            Self::Programs => "Programs",
            Self::Video => "Video",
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
            Self::Other => "\u{e2bc}",
        }
    }

    fn matches(self, filename: &str) -> bool {
        let ext = filename.rsplit('.').next().unwrap_or("").to_lowercase();
        match self {
            Self::All => true,
            Self::Compressed => matches!(ext.as_str(), "zip" | "rar" | "7z" | "tar" | "gz" | "xz" | "bz2"),
            Self::Documents => matches!(ext.as_str(), "pdf" | "doc" | "docx" | "txt" | "xls" | "xlsx" | "ppt"),
            Self::Music => matches!(ext.as_str(), "mp3" | "flac" | "aac" | "ogg" | "wav" | "m4a"),
            Self::Programs => matches!(ext.as_str(), "exe" | "msi" | "apk" | "deb" | "rpm" | "dmg"),
            Self::Video => matches!(ext.as_str(), "mp4" | "mkv" | "avi" | "mov" | "webm" | "flv" | "ts"),
            Self::Other => !Self::Compressed.matches(filename)
                && !Self::Documents.matches(filename)
                && !Self::Music.matches(filename)
                && !Self::Programs.matches(filename)
                && !Self::Video.matches(filename),
        }
    }
}

impl std::fmt::Display for FileCategory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

// ─── Status Filter (tree section) ────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StatusGroup {
    Active,
    Finished,
    Queues,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SidebarItem {
    Category(FileCategory),
    Group(StatusGroup),
}

impl SidebarItem {
    fn matches_task(&self, task: &DownloadTask) -> bool {
        match self {
            SidebarItem::Category(cat) => cat.matches(&task.filename),
            SidebarItem::Group(StatusGroup::Active) => matches!(
                task.status,
                DownloadStatus::Downloading | DownloadStatus::Probing | DownloadStatus::Paused | DownloadStatus::Queued
            ),
            SidebarItem::Group(StatusGroup::Finished) => {
                matches!(task.status, DownloadStatus::Completed)
            }
            SidebarItem::Group(StatusGroup::Queues) => {
                matches!(task.status, DownloadStatus::Queued)
            }
        }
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
    error_banner: Option<String>,
    open_menu: Option<MenuKind>,
    show_about: bool,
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
    IpcAddDownload(AddDownloadRequest),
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
    DeleteHistoryOnly(Uuid),
    DeleteWithFile(Uuid),
    DeleteCancel,
}

impl CdmApp {
    fn new() -> (Self, Task<Message>) {
        let state_path = default_state_path();
        let load_path = state_path.clone();
        let config = load_config_sync();
        (
            Self {
                manager: Arc::new(DownloadManager::new(EngineConfig::default())),
                state_path,
                config: config.clone(),
                info: None,
                delete_confirm: None,
                tasks: Vec::new(),
                selected: SidebarItem::Category(FileCategory::All),
                speed_limit: SpeedLimitOption::Unlimited,
                url_input: String::new(),
                save_dir_input: config
                    .save_dir
                    .filter(|d| !d.trim().is_empty())
                    .unwrap_or_else(default_download_dir),
                show_add_bar: false,
                error_banner: None,
                open_menu: None,
                show_about: false,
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
        let mut task = DownloadTask::new(url, filename, dest);
        task.save_dir = Some(save_dir);
        task.description = description;

        self.tasks.insert(0, DownloadItem { task: task.clone(), speed_bps: 0 });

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
        self.tasks.insert(0, DownloadItem { task, speed_bps: 0 });
        self.persist_tasks()
    }

    fn persist_tasks(&self) -> Task<Message> {
        let path = self.state_path.clone();
        let snapshot: Vec<DownloadTask> = self.tasks.iter().map(|i| i.task.clone()).collect();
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
        Subscription::batch([engine_sub, ipc_sub])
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
            Message::Reload => {
                let path = self.state_path.clone();
                Task::perform(
                    async move { load_tasks(&path).await.unwrap_or_default() },
                    Message::TasksLoaded,
                )
            }
            Message::Exit => iced::exit(),
            Message::TasksLoaded(loaded) => {
                self.tasks = loaded.into_iter().map(|task| DownloadItem { task, speed_bps: 0 }).collect();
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
                self.open_info_dialog(req.url, req.filename)
            }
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
                let manager = Arc::clone(&self.manager);
                Task::perform(
                    async move { manager.pause(id).await.map_err(|e| e.to_string()) },
                    |res| match res { Ok(()) => Message::ActionFailed(String::new()), Err(e) => Message::ActionFailed(e) },
                )
            }
            Message::Resume(id) => {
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
                let manager = Arc::clone(&self.manager);
                self.tasks.retain(|i| i.task.id != id);
                self.delete_confirm = None;
                let persist = self.persist_tasks();
                let remove = Task::perform(
                    async move {
                        let _ = manager.pause(id).await;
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
        self.tasks.iter().filter(|i| item.matches_task(&i.task)).count()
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

        let content_area = row![sidebar, table].height(Length::Fill);

        let mut root = column![menubar, toolbar];
        if let Some(bar) = add_bar { root = root.push(bar); }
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
                ("Stop All", Message::StopAll),
                ("Delete Completed", Message::ClearCompleted),
            ],
            MenuKind::File => vec![
                ("Open Download Folder", Message::OpenFolder(PathBuf::from(self.save_dir_input.clone()))),
                ("Exit", Message::Exit),
            ],
            MenuKind::Downloads => vec![
                ("Stop All", Message::StopAll),
                ("Delete Completed", Message::ClearCompleted),
            ],
            MenuKind::View => vec![
                ("Reload List", Message::Reload),
                ("Toggle Add Bar", Message::ToggleAddBar),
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

        const CATEGORIES: [FileCategory; 7] = FileCategory::ALL;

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
                    text(label.to_string()).size(10),
                ]
                .align_x(Alignment::Center)
                .spacing(3)
                .width(Length::Fill),
            )
            .width(Length::Fixed(74.0))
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

        let toolbar_items: Element<'_, Message> = row![
            btn("\u{e145}", "Add URL", Some(Message::ToggleAddBar)),
            sep(),
            btn("\u{e037}", "Resume", None),
            btn("\u{e047}", "Stop", None),
            btn("\u{e047}", "Stop All", Some(Message::StopAll)),
            sep(),
            btn("\u{e872}", "Delete", None),
            btn("\u{e16c}", "Del Completed", Some(Message::ClearCompleted)),
            sep(),
            container(
                column![
                    text("Speed Limit").size(9).color(theme::TEXT_DIM),
                    pick_list(&SpeedLimitOption::ALL[..], Some(self.speed_limit), Message::SelectSpeedLimit)
                        .text_size(11)
                        .padding([3, 6]),
                ]
                .spacing(2)
                .width(Length::Fixed(110.0)),
            )
            .padding([0, 6]),
        ]
        .spacing(0)
        .align_y(Alignment::Center)
        .into();

        container(toolbar_items)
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

    fn view_sidebar(&self) -> Element<'_, Message> {
        let all_count = self.count_in_sidebar(SidebarItem::Category(FileCategory::All));

        let mut col = column![
            container(
                row![
                    text("Categories").size(11).color(theme::TEXT_DIM),
                    iced::widget::horizontal_space(),
                    icon("\u{e5cf}", 14.0).color(theme::TEXT_DIM),
                ]
                .align_y(Alignment::Center)
                .width(Length::Fill),
            )
            .padding([8, 10])
            .width(Length::Fill),
        ]
        .spacing(1);

        // Baris parent: All Downloads
        let all_item = SidebarItem::Category(FileCategory::All);
        col = col.push(
            button(
                row![
                    icon("\u{e5cf}", 15.0).color(theme::TEXT_DIM),
                    text(format!("All Downloads ({})", all_count)).size(13),
                ]
                .spacing(4)
                .align_y(Alignment::Center)
                .width(Length::Fill),
            )
            .width(Length::Fill)
            .padding([5, 10])
            .style(theme::sidebar_item_style(self.selected == all_item))
            .on_press(Message::SelectSidebar(all_item)),
        );

        // Anak-anak kategori (indent)
        for cat in FileCategory::ALL.into_iter().skip(1) {
            let count = self.count_in_sidebar(SidebarItem::Category(cat));
            let item = SidebarItem::Category(cat);
            col = col.push(
                button(
                    row![
                        iced::widget::horizontal_space().width(Length::Fixed(16.0)),
                        icon(cat.icon(), 15.0),
                        text(format!("{} ({})", cat.label(), count)).size(13),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center)
                    .width(Length::Fill),
                )
                .width(Length::Fill)
                .padding([5, 10])
                .style(theme::sidebar_item_style(self.selected == item))
                .on_press(Message::SelectSidebar(item)),
            );
        }

        // Status groups
        col = col.push(
            container(horizontal_rule(1))
                .padding([6, 10])
                .width(Length::Fill)
                .style(|_t: &Theme| container::Style {
                    background: Some(iced::Background::Color(theme::BORDER_SUBTLE)),
                    ..Default::default()
                }),
        );
        for (ic, label, group) in [
            ("\u{e03b}", "Unfinished", StatusGroup::Active),
            ("\u{e86c}", "Finished", StatusGroup::Finished),
            ("\u{e8b5}", "Queues", StatusGroup::Queues),
        ] {
            let count = self.count_in_sidebar(SidebarItem::Group(group));
            let item = SidebarItem::Group(group);
            col = col.push(
                button(
                    row![
                        icon("\u{e5cc}", 15.0).color(theme::TEXT_DIM),
                        icon(ic, 15.0),
                        text(format!("{label} ({count})")).size(13),
                    ]
                    .spacing(4)
                    .align_y(Alignment::Center)
                    .width(Length::Fill),
                )
                .width(Length::Fill)
                .padding([5, 10])
                .style(theme::sidebar_item_style(self.selected == item))
                .on_press(Message::SelectSidebar(item)),
            );
        }

        container(scrollable(col).width(Length::Fill))
            .width(Length::Fixed(200.0))
            .height(Length::Fill)
            .style(theme::sidebar_style)
            .into()
    }

    fn view_table(&self) -> Element<'_, Message> {
        let visible: Vec<&DownloadItem> = self.tasks.iter()
            .filter(|i| self.selected.matches_task(&i.task))
            .collect();

        let hdr = |label: &'static str| text(label).size(11).color(theme::TEXT_DIM);

        let header = container(
            row![
                hdr("Source").width(Length::Fixed(COL_SRC)),
                hdr("File Name").width(Length::Fill),
                hdr("Size").width(Length::Fixed(COL_SIZE)),
                hdr("Status").width(Length::Fixed(COL_STATUS)),
                hdr("Time Left").width(Length::Fixed(COL_ETA)),
                hdr("Transfer Rate").width(Length::Fixed(COL_RATE)),
                hdr("Actions").width(Length::Fixed(COL_ACT)),
            ]
            .spacing(ROW_SPACING)
            .padding([7, ROW_PAD_X])
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .style(theme::header_row_style);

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
            for (idx, item) in visible.into_iter().enumerate() {
                rows_col = rows_col.push(self.view_table_row(item, idx % 2 == 1));
            }
            scrollable(rows_col).width(Length::Fill).into()
        };

        column![header, rows]
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }

    fn view_table_row(&self, item: &DownloadItem, alt: bool) -> Element<'_, Message> {
        let task = &item.task;

        // Source badge
        let source_badge: Element<'_, Message> = container(
            text("Web").size(10).color(iced::Color::WHITE),
        )
        .padding([2, 6])
        .style(theme::badge_style(theme::BADGE_WEB))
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

        // Time left
        let eta = match &task.status {
            DownloadStatus::Downloading => format_eta(task.downloaded_bytes, task.total_bytes, item.speed_bps),
            _ => "--".into(),
        };

        // Transfer rate
        let rate = match &task.status {
            DownloadStatus::Downloading => format_speed(item.speed_bps),
            _ => "--".into(),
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

        let row_content = row![
            source_cell,
            row![
                icon(file_icon, 15.0).color(theme::TEXT_DIM),
                column![
                    text(truncate_text(&task.filename, 55)).size(13),
                    text(truncate_text(&task.url, 70)).size(10).color(theme::TEXT_DIM),
                ]
                .spacing(1),
            ]
            .spacing(6)
            .align_y(Alignment::Center)
            .width(Length::Fill),
            text(size_text).size(12).width(Length::Fixed(COL_SIZE)),
            status_cell,
            text(eta).size(12).color(theme::TEXT_DIM).width(Length::Fixed(COL_ETA)),
            text(rate).size(12).width(Length::Fixed(COL_RATE)),
            actions,
        ]
        .spacing(ROW_SPACING)
        .padding([7, ROW_PAD_X])
        .align_y(Alignment::Center);

        container(row_content)
            .width(Length::Fill)
            .style(theme::row_style(alt))
            .into()
    }

    fn view_statusbar(&self) -> Element<'_, Message> {
        let total = self.tasks.len();
        let active = self.active_count();
        let speed = self.total_speed();

        container(
            row![
                text(format!("{total} download(s)")).size(12).color(theme::TEXT_DIM),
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

