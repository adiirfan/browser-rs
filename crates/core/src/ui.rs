//! Pure-Rust UI state machine, layout metrics, touch/scroll physics, and
//! host command queue for Holo Browser v2.1 (Core + Torrents + yt-dlp + Video/MediaSession).

use std::time::{Duration, Instant};

use serde::Deserialize;

use crate::player::{format_time_ms, is_video_file, EmbeddedPlayer, PlayerGesture, RepeatMode};
use crate::store::{BrowserStore, DownloadItem, DownloadStatus, PlaylistVideo, SavedTab};
use crate::suggestions::{build_suggestions, Suggestion};
use crate::url::{display_url, extract_host, resolve_input};

pub const TOP_BAR_DP: f32 = 56.0;
pub const BOT_BAR_DP: f32 = 48.0;
pub const HEADER_DP: f32 = 52.0;
/// Width of the toolbar back button (only shown when `show_back_button` is set).
pub const BACK_BTN_DP: f32 = 44.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChromeMenuAction {
    NewTab,
    NewPrivateTab,
    WatchInHoloPlayer,
    AddToVideoPlaylist,
    VideoPlaylist,
    DownloadVideoYtDlp,
    Bookmarks,
    History,
    Downloads,
    Torrents,
    Adblock,
    Share,
    FindInPage,
    HidePageElement,
    DesktopSite,
    DarkPages,
    Settings,
}

pub const DIALOG_HOMEPAGE: i32 = 1;
pub const DIALOG_ADD_BOOKMARK: i32 = 2;
pub const DIALOG_EDIT_BOOKMARK: i32 = 3;
pub const DIALOG_ADD_BLOCKLIST: i32 = 4;
pub const DIALOG_ADD_MAGNET: i32 = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Browsing,
    UrlEdit,
    Tabs,
    Bookmarks,
    History,
    Downloads,
    Adblock,
    Settings,
    VideoPlayer,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DownloadTab {
    Files,
    Torrents,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct TorrentFileStat {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub done: u64,
    #[serde(default)]
    pub selected: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct TorrentStat {
    pub id: usize,
    #[serde(default)]
    pub info_hash: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub done: u64,
    #[serde(default)]
    pub total: u64,
    #[serde(default)]
    pub uploaded: u64,
    #[serde(default)]
    pub down_bps: u64,
    #[serde(default)]
    pub up_bps: u64,
    #[serde(default)]
    pub peers: u32,
    #[serde(default)]
    pub finished: bool,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub files: Vec<TorrentFileStat>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct VideoFormat {
    pub label: String,
    pub selector: String,
    #[serde(default)]
    pub detail: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct VideoState {
    pub tab_id: u64,
    pub playing: bool,
    pub time: f64,
    pub duration: f64,
    pub rate: f32,
    pub title: String,
    pub page_url: String,
    pub src_url: String,
    pub fullscreen: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Overlay {
    None,
    Menu,
    SslInfo,
    LinkContext { url: String, is_image: bool },
    VideoFormats {
        loading: bool,
        page_url: String,
        title: String,
        formats: Vec<VideoFormat>,
        error: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BottomMode {
    Nav,
    FindInPage { query: String, active: i32, total: i32 },
    ElementPicker { label: String, has_selection: bool },
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct SslInfo {
    pub host: String,
    pub is_https: bool,
    pub issued_to_cn: String,
    pub issued_to_o: String,
    pub issued_by_cn: String,
    pub issued_by_o: String,
    pub valid_from: String,
    pub valid_until: String,
}

#[derive(Clone, Debug)]
pub struct Tab {
    pub id: u64,
    pub url: String,
    pub title: String,
    pub progress: i32,
    pub loading: bool,
    pub loaded: bool,
    pub can_back: bool,
    pub can_forward: bool,
    pub incognito: bool,
    pub desktop_mode: bool,
    pub opener_tab_id: Option<u64>,
    pub blocked_count: u32,
    pub ssl: Option<SslInfo>,
    pub thumb_gen: u64,
}

impl Tab {
    pub fn thumb_key(&self) -> String {
        format!("tab:{}:{}", self.id, self.thumb_gen)
    }

    pub fn display_title(&self) -> &str {
        if !self.title.trim().is_empty() {
            &self.title
        } else if !self.url.is_empty() {
            &self.url
        } else if self.incognito {
            "Private Tab"
        } else {
            "New Tab"
        }
    }
}

#[derive(Clone, Debug)]
pub enum AppCmd {
    SyncWebViewLayout { visible: bool, interactive: bool, top_px: i32, bottom_px: i32 },
    CreateWebView { tab_id: u64, incognito: bool, desktop: bool, url: String },
    AttachPopupWebView { tab_id: u64, popup_token: u64, incognito: bool, desktop: bool },
    SwitchWebView { tab_id: u64 },
    CloseWebView { tab_id: u64 },
    LoadUrl { tab_id: u64, url: String },
    GoBack(u64),
    GoForward(u64),
    Reload(u64),
    StopLoading(u64),
    SetDesktopMode { tab_id: u64, enabled: bool },
    ApplyWebSettings { js: bool, third_party_cookies: bool, force_dark: bool, do_not_track: bool },
    CaptureTabThumb(u64),
    ShowUrlInput { show: bool, initial_text: String, select_all: bool, top_px: i32, height_px: i32, left_px: i32, right_px: i32 },
    ShowFindInput { show: bool, initial_text: String, top_px: i32, height_px: i32, left_px: i32, right_px: i32 },
    FindInPage { tab_id: u64, query: String },
    FindNext { tab_id: u64, forward: bool },
    ClearFind(u64),
    StartElementPicker(u64),
    PickerBigger(u64),
    PickerSmaller(u64),
    PickerCommit(u64),
    StopElementPicker(u64),
    InjectHideCss { tab_id: u64, css: String },
    FetchSuggestions { query: String, engine_url: String },
    UpdateBlockLists,
    StartDownload { id: u64, url: String, filename: String, mime: String, blob_token: u64 },
    OpenDownload { path: String, mime: String },
    ForgetManagedDownload(u64),
    ShareText(String),
    CopyText(String),
    ClearBrowserData { cache: bool, cookies: bool },
    CheckForUpdates,
    ShowPromptDialog { kind: i32, title: String, hint1: String, val1: String, hint2: String, val2: String },
    // v2.1: Torrents, yt-dlp, and Web Video controls
    TorrentEnsureStarted,
    TorrentAddMagnet(String),
    TorrentAddUrl(String),
    TorrentPause(usize),
    TorrentResume(usize),
    TorrentRemove { id: usize, delete_files: bool },
    YtDlpFetchFormats(String),
    YtDlpResolveStream { page_url: String, title: String },
    YtDlpDownload { id: u64, page_url: String, format_selector: String, title: String },
    VideoCmd { tab_id: u64, cmd_json: String },
    // Embedded Holo Video (video-rs) GPU player commands
    PlayerOpen { source_url: String, page_url: String, title: String, start_ms: i64 },
    PlayerClose,
    PlayerTogglePlay,
    PlayerReplay,
    PlayerSeekTo(i64),
    PlayerSetSpeed(f32),
    PlayerSetBrightness(f32),
    PlayerSetVolume(f32),
    PlayerToggleRotate,
    ExitWebFullscreen(u64),
    SaveStore,
    ExitApp,
}

#[derive(Clone, Copy, Debug)]
pub struct TouchTrack {
    pub active: bool,
    pub start_x: f32,
    pub start_y: f32,
    pub last_y: f32,
    pub last_t: Instant,
    pub dragging: bool,
    pub vel_y: f32,
}

impl Default for TouchTrack {
    fn default() -> Self {
        Self {
            active: false,
            start_x: 0.0,
            start_y: 0.0,
            last_y: 0.0,
            last_t: Instant::now(),
            dragging: false,
            vel_y: 0.0,
        }
    }
}

pub struct BrowserState {
    pub store: BrowserStore,
    pub tabs: Vec<Tab>,
    pub active_tab: usize,
    pub next_tab_id: u64,

    pub screen: Screen,
    pub download_tab: DownloadTab,
    pub overlay: Overlay,
    pub bottom_mode: BottomMode,

    pub url_draft: String,
    pub remote_suggestions: Vec<String>,
    pub suggestions: Vec<Suggestion>,

    pub blocklist_updating: bool,
    pub blocklist_ready: bool,
    pub editing_bookmark_id: Option<u64>,

    // v2.1 state
    pub torrents: Vec<TorrentStat>,
    pub torrent_running: bool,
    pub active_video: Option<VideoState>,
    pub video_bar_dismissed_url: String,
    pub player: EmbeddedPlayer,

    pub density: f32,
    pub width: f32,
    pub height: f32,
    pub top_ins: f32,
    pub bot_ins: f32,
    /// iOS has no system back button, so the toolbar draws its own there.
    pub show_back_button: bool,

    pub scroll_y: f32,
    pub max_scroll: f32,
    pub fling_vel: f32,
    pub last_frame: Instant,
    pub touch: TouchTrack,

    pub toast: Option<(String, Instant)>,
    pub update_status: String,
    pub cmds: Vec<AppCmd>,
    last_wv_layout: Option<(bool, bool, i32, i32)>,
}

impl BrowserState {
    pub fn new(store: BrowserStore) -> Self {
        Self {
            store,
            tabs: Vec::new(),
            active_tab: 0,
            next_tab_id: 1,
            screen: Screen::Browsing,
            download_tab: DownloadTab::Files,
            overlay: Overlay::None,
            bottom_mode: BottomMode::Nav,
            url_draft: String::new(),
            remote_suggestions: Vec::new(),
            suggestions: Vec::new(),
            blocklist_updating: false,
            blocklist_ready: false,
            editing_bookmark_id: None,
            torrents: Vec::new(),
            torrent_running: false,
            active_video: None,
            video_bar_dismissed_url: String::new(),
            player: EmbeddedPlayer::new(),
            density: 3.0,
            width: 1080.0,
            height: 2160.0,
            top_ins: 0.0,
            bot_ins: 0.0,
            show_back_button: false,
            scroll_y: 0.0,
            max_scroll: 0.0,
            fling_vel: 0.0,
            last_frame: Instant::now(),
            touch: TouchTrack::default(),
            toast: None,
            update_status: String::new(),
            cmds: Vec::new(),
            last_wv_layout: None,
        }
    }

    pub fn toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now() + Duration::from_millis(2400)));
    }

    pub fn expire_toast(&mut self) -> bool {
        if let Some((_, until)) = &self.toast {
            if Instant::now() >= *until {
                self.toast = None;
                return true;
            }
        }
        false
    }

    pub fn active(&self) -> Option<&Tab> {
        self.tabs.get(self.active_tab)
    }

    pub fn active_mut(&mut self) -> Option<&mut Tab> {
        self.tabs.get_mut(self.active_tab)
    }

    pub fn tab_by_id_mut(&mut self, id: u64) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|t| t.id == id)
    }

    pub fn top_bar_bottom(&self) -> f32 {
        self.top_ins + TOP_BAR_DP * self.density
    }

    /// Space taken by the toolbar back button (0 when it is not shown).
    pub fn back_btn_width_px(&self) -> f32 {
        if self.show_back_button { BACK_BTN_DP * self.density } else { 0.0 }
    }

    pub fn bot_bar_height_px(&self) -> f32 {
        if matches!(self.bottom_mode, BottomMode::ElementPicker { .. }) {
            BOT_BAR_DP * self.density
        } else {
            0.0
        }
    }

    pub fn bot_bar_top(&self) -> f32 {
        self.height - self.bot_ins - self.bot_bar_height_px()
    }

    pub fn header_bottom(&self) -> f32 {
        self.top_ins + HEADER_DP * self.density
    }

    pub fn webview_should_be_visible(&self) -> bool {
        self.screen == Screen::Browsing && !self.tabs.is_empty()
    }

    pub fn sync_webview_layout(&mut self) {
        let vis = self.webview_should_be_visible();
        let interactive = vis && self.overlay == Overlay::None;
        let top = self.top_bar_bottom().round() as i32;
        let bot = (self.bot_ins + self.bot_bar_height_px()).round() as i32;
        let cur = (vis, interactive, top, bot);
        if self.last_wv_layout != Some(cur) {
            self.last_wv_layout = Some(cur);
            self.cmds.push(AppCmd::SyncWebViewLayout { visible: vis, interactive, top_px: top, bottom_px: bot });
        }
    }

    pub fn bootstrap_initial_tabs(&mut self, external_url: Option<String>) {
        if let Some(u) = &external_url {
            if u.starts_with("magnet:") || is_torrent_url(u) {
                if self.tabs.is_empty() {
                    let hp = self.store.settings.homepage.clone();
                    self.open_new_tab(hp, false);
                }
                if u.starts_with("magnet:") {
                    self.start_magnet_torrent(u.clone());
                } else {
                    self.start_torrent_url(u.clone());
                }
                return;
            }
        }
        if !self.tabs.is_empty() {
            if let Some(url) = external_url {
                self.open_new_tab(url, false);
            }
            return;
        }
        self.cmds.push(AppCmd::ApplyWebSettings {
            js: self.store.settings.js_enabled,
            third_party_cookies: self.store.settings.third_party_cookies,
            force_dark: self.store.settings.force_dark_pages,
            do_not_track: self.store.settings.do_not_track,
        });

        let saved = self.store.saved_tabs.clone();
        let saved_idx = self.store.saved_active_tab;
        if !saved.is_empty() {
            let ids: Vec<u64> = saved.iter().map(|_| self.alloc_tab_id()).collect();
            for (st, &id) in saved.into_iter().zip(&ids) {
                self.tabs.push(Tab {
                    id,
                    url: st.url,
                    title: st.title,
                    progress: 0,
                    loading: false,
                    loaded: false,
                    can_back: false,
                    can_forward: false,
                    incognito: false,
                    desktop_mode: st.desktop_mode,
                    opener_tab_id: st.opener.and_then(|i| ids.get(i).copied()),
                    blocked_count: 0,
                    ssl: None,
                    thumb_gen: 0,
                });
            }
            self.active_tab = saved_idx.min(self.tabs.len().saturating_sub(1));
            if let Some(url) = external_url {
                self.open_new_tab(url, false);
            } else {
                self.ensure_tab_loaded(self.active_tab);
                if let Some(tab) = self.active() {
                    self.cmds.push(AppCmd::SwitchWebView { tab_id: tab.id });
                }
            }
        } else {
            let start_url = external_url.unwrap_or_else(|| self.store.settings.homepage.clone());
            self.open_new_tab(start_url, false);
        }
        self.sync_webview_layout();
    }

    pub fn start_magnet_torrent(&mut self, uri: String) {
        self.torrent_running = true;
        self.download_tab = DownloadTab::Torrents;
        self.open_screen(Screen::Downloads);
        self.cmds.push(AppCmd::TorrentEnsureStarted);
        self.cmds.push(AppCmd::TorrentAddMagnet(uri));
        self.toast("Adding magnet torrent...");
    }

    pub fn start_torrent_url(&mut self, url: String) {
        self.torrent_running = true;
        self.download_tab = DownloadTab::Torrents;
        self.open_screen(Screen::Downloads);
        self.cmds.push(AppCmd::TorrentEnsureStarted);
        self.cmds.push(AppCmd::TorrentAddUrl(url));
        self.toast("Adding .torrent file...");
    }

    pub fn request_ytdlp_for_active(&mut self) {
        let Some(tab) = self.active().cloned() else {
            self.toast("No active page");
            return;
        };
        if !(tab.url.starts_with("http://") || tab.url.starts_with("https://")) {
            self.toast("Open a video page first");
            return;
        }
        self.screen = Screen::Browsing;
        self.overlay = Overlay::VideoFormats {
            loading: true,
            page_url: tab.url.clone(),
            title: tab.display_title().to_string(),
            formats: Vec::new(),
            error: None,
        };
        self.sync_webview_layout();
        self.cmds.push(AppCmd::YtDlpFetchFormats(tab.url));
    }

    pub fn on_video_formats(&mut self, page_url: String, title: String, formats: Vec<VideoFormat>, error: Option<String>) {
        if let Overlay::VideoFormats { page_url: cur_url, .. } = &self.overlay {
            if *cur_url == page_url {
                self.overlay = Overlay::VideoFormats {
                    loading: false,
                    page_url,
                    title,
                    formats,
                    error,
                };
            }
        }
    }

    pub fn on_torrent_stats_json(&mut self, json: &str) {
        if let Ok(list) = serde_json::from_str::<Vec<TorrentStat>>(json) {
            self.torrents = list;
            self.torrent_running = true;
        }
    }

    pub fn watch_active_in_holo_player(&mut self) {
        self.overlay = Overlay::None;
        self.sync_webview_layout();
        let Some(tab) = self.active().cloned() else {
            self.toast("No active page");
            return;
        };
        if !(tab.url.starts_with("http://") || tab.url.starts_with("https://")) {
            self.toast("Open a video page first");
            return;
        }
        // Enter native HTML5 fullscreen directly inside WebView so our Rust GL HUD
        // drives the live video without yt-dlp or Cloudflare impersonation issues.
        self.cmds.push(AppCmd::VideoCmd {
            tab_id: tab.id,
            cmd_json: r#"{"cmd":"enter"}"#.into(),
        });
    }

    pub fn open_embedded_player(&mut self, title: String, source_url: String, page_url: String, start_ms: i64, from_downloads: bool) {
        self.player.queue.clear();
        self.player.queue_index = 0;
        self.player.queue_is_saved_playlist = false;
        self.open_embedded_player_keep_queue(title, source_url, page_url, start_ms, from_downloads);
    }

    fn open_embedded_player_keep_queue(&mut self, title: String, source_url: String, page_url: String, start_ms: i64, from_downloads: bool) {
        self.close_url_edit();
        self.overlay = Overlay::None;
        self.player.open(title.clone(), source_url.clone(), page_url.clone(), start_ms, from_downloads);
        self.screen = Screen::VideoPlayer;
        self.sync_webview_layout();
        if source_url.is_empty() && (page_url.starts_with("http://") || page_url.starts_with("https://")) {
            self.cmds.push(AppCmd::YtDlpResolveStream { page_url, title });
        } else {
            self.cmds.push(AppCmd::PlayerOpen { source_url, page_url, title, start_ms });
        }
    }

    pub fn open_embedded_queue(&mut self, items: Vec<PlaylistVideo>, start_idx: usize, from_downloads: bool, is_saved_playlist: bool) {
        if items.is_empty() {
            return;
        }
        self.player.queue = items;
        self.player.queue_is_saved_playlist = is_saved_playlist;
        let idx = start_idx.min(self.player.queue.len() - 1);
        self.player_play_queue_index(idx, from_downloads);
    }

    pub fn player_play_queue_index(&mut self, idx: usize, from_downloads: bool) {
        let Some(item) = self.player.queue.get(idx).cloned() else {
            return;
        };
        self.player.queue_index = idx;
        self.open_embedded_player_keep_queue(item.title, item.source_url, item.page_url, 0, from_downloads);
    }

    pub fn player_play_next(&mut self, from_completion: bool) {
        if self.player.queue.is_empty() {
            return;
        }
        let from_dl = self.player.return_to_downloads;
        if self.player.queue_index + 1 < self.player.queue.len() {
            let next = self.player.queue_index + 1;
            self.player_play_queue_index(next, from_dl);
            if from_completion {
                self.player.flash(format!("Next: {}", self.player.title));
            }
            return;
        }
        if self.player.repeat_mode == RepeatMode::All {
            self.player_play_queue_index(0, from_dl);
            self.player.flash("Looping playlist");
        } else if !from_completion {
            self.player.flash("End of playlist");
        }
    }

    pub fn player_play_prev(&mut self) {
        if self.player.pos_ms > 3_500 {
            self.player.pos_ms = 0;
            self.player.completed = false;
            self.cmds.push(AppCmd::PlayerSeekTo(0));
            self.player.show_hud();
            return;
        }
        let from_dl = self.player.return_to_downloads;
        if self.player.queue_index > 0 {
            let prev = self.player.queue_index - 1;
            self.player_play_queue_index(prev, from_dl);
        } else if self.player.repeat_mode == RepeatMode::All && !self.player.queue.is_empty() {
            let last = self.player.queue.len() - 1;
            self.player_play_queue_index(last, from_dl);
        } else {
            self.player_replay();
        }
    }

    pub fn player_replay(&mut self) {
        self.player.completed = false;
        self.player.pos_ms = 0;
        self.player.playing = true;
        self.player.flash("Replaying");
        self.player.show_hud();
        if let Some(tid) = self.player.web_tab_id {
            self.cmds.push(AppCmd::VideoCmd { tab_id: tid, cmd_json: r#"{"cmd":"replay"}"#.into() });
        } else {
            self.cmds.push(AppCmd::PlayerReplay);
        }
    }

    fn emit_player_toggle(&mut self) {
        if let Some(tid) = self.player.web_tab_id {
            self.player.playing = !self.player.playing;
            self.cmds.push(AppCmd::VideoCmd { tab_id: tid, cmd_json: r#"{"cmd":"toggle"}"#.into() });
        } else {
            self.cmds.push(AppCmd::PlayerTogglePlay);
        }
    }

    fn emit_player_seek(&mut self, target_ms: i64) {
        if let Some(tid) = self.player.web_tab_id {
            let sec = (target_ms.max(0) as f64) / 1000.0;
            self.cmds.push(AppCmd::VideoCmd {
                tab_id: tid,
                cmd_json: format!(r#"{{"cmd":"seekTo","t":{sec:.3}}}"#),
            });
        } else {
            self.cmds.push(AppCmd::PlayerSeekTo(target_ms));
        }
    }

    fn emit_player_skip(&mut self, delta_sec: i32) {
        if let Some(tid) = self.player.web_tab_id {
            if self.player.dur_ms > 0 {
                let target = (self.player.pos_ms + (delta_sec as i64) * 1000).clamp(0, self.player.dur_ms);
                self.player.pos_ms = target;
            }
            self.cmds.push(AppCmd::VideoCmd {
                tab_id: tid,
                cmd_json: format!(r#"{{"cmd":"seekBy","s":{delta_sec}}}"#),
            });
        } else {
            let target = (self.player.pos_ms + (delta_sec as i64) * 1000).clamp(0, self.player.dur_ms.max(0));
            self.player.pos_ms = target;
            self.cmds.push(AppCmd::PlayerSeekTo(target));
        }
    }

    fn emit_player_speed(&mut self, speed: f32) {
        if let Some(tid) = self.player.web_tab_id {
            self.cmds.push(AppCmd::VideoCmd {
                tab_id: tid,
                cmd_json: format!(r#"{{"cmd":"rate","v":{speed:.2}}}"#),
            });
        } else {
            self.cmds.push(AppCmd::PlayerSetSpeed(speed));
        }
    }

    pub fn on_web_fullscreen_entered(&mut self, tab_id: u64, fallback_title: String, brightness: f32, volume: f32) {
        self.close_url_edit();
        self.overlay = Overlay::None;
        let (title, page_url, playing, pos_ms, dur_ms, rate) = match &self.active_video {
            Some(v) if v.tab_id == tab_id => (
                if !v.title.trim().is_empty() { v.title.clone() } else { fallback_title },
                v.page_url.clone(),
                v.playing,
                (v.time.max(0.0) * 1000.0) as i64,
                if v.duration > 0.0 { (v.duration * 1000.0) as i64 } else { 0 },
                v.rate,
            ),
            _ => {
                let page_url = self.active().map(|t| t.url.clone()).unwrap_or_default();
                let t = if !fallback_title.trim().is_empty() {
                    fallback_title
                } else {
                    self.active().map(|t| t.display_title().to_string()).unwrap_or_default()
                };
                (t, page_url, true, 0, 0, 1.0)
            }
        };
        self.player.queue.clear();
        self.player.queue_index = 0;
        self.player.queue_is_saved_playlist = false;
        self.player.open_web_fullscreen(tab_id, title, page_url, playing, pos_ms, dur_ms, rate, brightness, volume);
        self.screen = Screen::VideoPlayer;
        self.sync_webview_layout();
    }

    pub fn on_web_fullscreen_exited(&mut self) {
        if self.screen == Screen::VideoPlayer && self.player.web_tab_id.is_some() {
            self.player.web_tab_id = None;
            self.player.queue_drawer_open = false;
            self.screen = Screen::Browsing;
            self.sync_webview_layout();
        }
    }

    pub fn on_player_completed(&mut self) {
        if self.screen != Screen::VideoPlayer {
            return;
        }
        match self.player.repeat_mode {
            RepeatMode::One => {
                self.player_replay();
            }
            RepeatMode::All | RepeatMode::Off => {
                let has_next = self.player.queue_index + 1 < self.player.queue.len()
                    || (self.player.repeat_mode == RepeatMode::All && self.player.queue.len() > 1);
                if has_next {
                    self.player_play_next(true);
                } else if self.player.repeat_mode == RepeatMode::All {
                    self.player_replay();
                } else {
                    self.player.playing = false;
                    self.player.completed = true;
                    if self.player.dur_ms > 0 {
                        self.player.pos_ms = self.player.dur_ms;
                    }
                    self.player.show_hud();
                }
            }
        }
    }

    pub fn add_active_to_video_playlist(&mut self) {
        self.overlay = Overlay::None;
        self.sync_webview_layout();
        let Some(tab) = self.active().cloned() else {
            self.toast("No active page");
            return;
        };
        let (title, source_url, page_url) = if let Some(v) = &self.active_video
            && v.tab_id == tab.id
            && !v.src_url.is_empty()
        {
            let t = if v.title.trim().is_empty() { tab.display_title().to_string() } else { v.title.clone() };
            (t, v.src_url.clone(), tab.url.clone())
        } else if tab.url.starts_with("http://") || tab.url.starts_with("https://") {
            (tab.display_title().to_string(), String::new(), tab.url.clone())
        } else {
            self.toast("Open a video page first");
            return;
        };
        if self.store.video_playlist.iter().any(|x| x.page_url == page_url && !page_url.is_empty()) {
            self.toast("Already in Video Playlist");
            return;
        }
        self.store.video_playlist.push(PlaylistVideo { title: title.clone(), source_url, page_url });
        self.cmds.push(AppCmd::SaveStore);
        self.toast(format!("Added \"{title}\" to Video Playlist"));
    }

    pub fn open_saved_video_playlist(&mut self) {
        self.overlay = Overlay::None;
        if self.store.video_playlist.is_empty() {
            // Fall back to downloaded videos if saved web playlist is empty
            let dl_vids: Vec<PlaylistVideo> = self
                .store
                .downloads
                .iter()
                .filter(|d| d.status == DownloadStatus::Done && !d.path.is_empty() && (is_video_file(&d.path) || is_video_file(&d.mime)))
                .map(|d| PlaylistVideo {
                    title: d.filename.clone(),
                    source_url: local_video_url(&d.path),
                    page_url: d.url.clone(),
                })
                .collect();
            if dl_vids.is_empty() {
                self.sync_webview_layout();
                self.toast("Video Playlist is empty — use Add to Video Playlist");
                return;
            }
            self.open_embedded_queue(dl_vids, 0, false, false);
            return;
        }
        let items = self.store.video_playlist.clone();
        self.open_embedded_queue(items, 0, false, true);
    }

    pub fn close_embedded_player(&mut self) {
        if self.screen != Screen::VideoPlayer {
            return;
        }
        if let Some(tid) = self.player.web_tab_id.take() {
            self.player.queue_drawer_open = false;
            self.screen = Screen::Browsing;
            self.cmds.push(AppCmd::ExitWebFullscreen(tid));
            self.sync_webview_layout();
            return;
        }
        let to_dl = self.player.return_to_downloads;
        self.player.queue_drawer_open = false;
        self.cmds.push(AppCmd::PlayerClose);
        self.screen = if to_dl { Screen::Downloads } else { Screen::Browsing };
        if !to_dl {
            let idx = self.active_tab;
            if self.ensure_tab_loaded(idx) {
                if let Some(tab) = self.active() {
                    self.cmds.push(AppCmd::SwitchWebView { tab_id: tab.id });
                }
            }
        }
        self.sync_webview_layout();
    }

    pub fn on_ytdlp_stream_resolved(&mut self, page_url: String, title: String, stream_url: String, error: String) {
        if self.screen != Screen::VideoPlayer || self.player.page_url != page_url {
            return;
        }
        if !error.trim().is_empty() || stream_url.trim().is_empty() {
            self.player.loading = false;
            self.player.error = Some(if error.trim().is_empty() {
                "No playable video stream found on this page".into()
            } else {
                error
            });
            self.player.show_hud();
            return;
        }
        if !title.trim().is_empty() {
            self.player.title = title.clone();
        }
        self.player.source_url = stream_url.clone();
        self.player.loading = true;
        self.player.error = None;
        self.cmds.push(AppCmd::PlayerOpen {
            source_url: stream_url,
            page_url,
            title: self.player.title.clone(),
            start_ms: self.player.pos_ms,
        });
    }

    pub fn on_player_status(&mut self, playing: bool, pos_ms: i64, dur_ms: i64, vw: u32, vh: u32, error: String) {
        if self.screen != Screen::VideoPlayer {
            return;
        }
        if !error.is_empty() {
            self.player.loading = false;
            self.player.playing = false;
            self.player.error = Some(error);
            self.player.show_hud();
            return;
        }
        if vw > 0 && vh > 0 {
            self.player.video_w = vw;
            self.player.video_h = vh;
            self.player.loading = false;
        }
        if dur_ms > 0 {
            self.player.dur_ms = dur_ms;
            self.player.loading = false;
        }
        if playing {
            self.player.loading = false;
            self.player.completed = false;
        }
        if self.player.gesture != PlayerGesture::ScrubBar && self.player.gesture != PlayerGesture::HorizontalSeek {
            self.player.pos_ms = pos_ms.max(0);
        }
        self.player.playing = playing;
    }

    pub fn on_video_state(&mut self, vs: VideoState) {
        if self.screen == Screen::VideoPlayer && self.player.web_tab_id == Some(vs.tab_id) {
            if !vs.title.trim().is_empty() {
                self.player.title = vs.title.clone();
            }
            if vs.duration > 0.0 {
                self.player.dur_ms = (vs.duration * 1000.0) as i64;
            }
            if self.player.gesture != PlayerGesture::ScrubBar && self.player.gesture != PlayerGesture::HorizontalSeek {
                self.player.pos_ms = (vs.time.max(0.0) * 1000.0) as i64;
            }
            if vs.rate > 0.1 {
                self.player.speed = vs.rate;
            }
            self.player.playing = vs.playing;
            self.player.loading = false;
            self.player.error = None;
            if vs.duration > 0.0 && !vs.playing && (vs.duration - vs.time).abs() < 0.6 {
                self.player.completed = true;
            } else if vs.playing {
                self.player.completed = false;
            }
        }
        if self.active().is_some_and(|t| t.id == vs.tab_id) {
            self.active_video = Some(vs);
        }
    }

    pub fn on_sniffed_stream(&mut self, tab_id: u64, stream_url: String) {
        if self.active().is_some_and(|t| t.id == tab_id) {
            let page_url = self.active().map(|t| t.url.clone()).unwrap_or_default();
            let title = self.active().map(|t| t.display_title().to_string()).unwrap_or_default();
            if let Some(v) = &mut self.active_video {
                if v.tab_id == tab_id {
                    v.src_url = stream_url;
                    return;
                }
            }
            self.active_video = Some(VideoState {
                tab_id,
                playing: false,
                time: 0.0,
                duration: -1.0,
                rate: 1.0,
                title,
                page_url,
                src_url: stream_url,
                fullscreen: false,
            });
        }
    }

    /// Called by WebChromeClient.onShowCustomView when the site enters fullscreen.
    /// Returns true if we have a direct/HLS stream to play in embedded Holo Video player!
    pub fn try_takeover_fullscreen(&mut self, tab_id: u64) -> bool {
        if self.screen != Screen::Browsing {
            return false;
        }
        if let Some(v) = self.active_video.clone() {
            if v.tab_id == tab_id && !v.src_url.is_empty() {
                let page_url = self.active().map(|t| t.url.clone()).unwrap_or(v.page_url);
                let title = if v.title.trim().is_empty() {
                    self.active().map(|t| t.display_title().to_string()).unwrap_or_else(|| "Holo Video".into())
                } else {
                    v.title
                };
                let start_ms = if v.duration > 2.0 && v.time >= v.duration - 1.5 {
                    0
                } else {
                    (v.time * 1000.0).max(0.0) as i64
                };
                self.cmds.push(AppCmd::VideoCmd { tab_id, cmd_json: r#"{"cmd":"pause"}"#.into() });
                self.open_embedded_player(title, v.src_url, page_url, start_ms, false);
                return true;
            }
        }
        false
    }

    fn ensure_tab_loaded(&mut self, idx: usize) -> bool {
        if let Some(tab) = self.tabs.get_mut(idx) {
            if !tab.loaded {
                tab.loaded = true;
                tab.loading = true;
                tab.progress = 10;
                let id = tab.id;
                let incognito = tab.incognito;
                let desktop = tab.desktop_mode;
                let url = tab.url.clone();
                self.cmds.push(AppCmd::CreateWebView {
                    tab_id: id,
                    incognito,
                    desktop,
                    url,
                });
                return true;
            }
        }
        false
    }

    fn alloc_tab_id(&mut self) -> u64 {
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        id
    }

    pub fn open_new_tab(&mut self, url: String, incognito: bool) {
        self.open_new_tab_with_opener(url, incognito, None);
    }

    pub fn open_child_tab(&mut self, parent_tab_id: u64, url: String) {
        let parent_incognito = self
            .tabs
            .iter()
            .find(|t| t.id == parent_tab_id)
            .map(|t| t.incognito)
            .unwrap_or(false);
        self.open_new_tab_with_opener(url, parent_incognito, Some(parent_tab_id));
    }

    pub fn open_popup_tab(&mut self, parent_tab_id: u64, popup_token: u64) {
        let (incognito, desktop) = self
            .tabs
            .iter()
            .find(|t| t.id == parent_tab_id)
            .map(|t| (t.incognito, t.desktop_mode))
            .unwrap_or((false, self.store.settings.desktop_default));
        self.active_video = None;
        let id = self.alloc_tab_id();
        self.tabs.push(Tab {
            id,
            url: String::new(),
            title: String::new(),
            progress: 10,
            loading: true,
            loaded: true,
            can_back: false,
            can_forward: false,
            incognito,
            desktop_mode: desktop,
            opener_tab_id: Some(parent_tab_id),
            blocked_count: 0,
            ssl: None,
            thumb_gen: 0,
        });
        self.active_tab = self.tabs.len() - 1;
        self.screen = Screen::Browsing;
        self.overlay = Overlay::None;
        self.exit_special_bottom_mode();
        self.cmds.push(AppCmd::AttachPopupWebView {
            tab_id: id,
            popup_token,
            incognito,
            desktop,
        });
        self.cmds.push(AppCmd::SwitchWebView { tab_id: id });
        self.save_session_snapshot();
        self.sync_webview_layout();
    }

    pub fn close_tab_by_id(&mut self, tab_id: u64) {
        if let Some(idx) = self.tabs.iter().position(|t| t.id == tab_id) {
            self.close_tab(idx);
        }
    }

    pub fn open_new_tab_with_opener(&mut self, url: String, incognito: bool, opener_tab_id: Option<u64>) {
        if url.starts_with("magnet:") {
            self.start_magnet_torrent(url);
            return;
        }
        if is_torrent_url(&url) {
            self.start_torrent_url(url);
            return;
        }
        if is_hls_playlist_url(&url) {
            if self.tabs.is_empty() {
                let hp = self.store.settings.homepage.clone();
                self.open_new_tab(hp, incognito);
            }
            let title = crate::url::filename_from_url(&url);
            self.open_embedded_player(title, url.clone(), url, 0, false);
            return;
        }
        self.active_video = None;
        let target = if url.trim().is_empty() {
            self.store.settings.homepage.clone()
        } else {
            url
        };
        let id = self.alloc_tab_id();
        let desktop = self.store.settings.desktop_default;
        self.tabs.push(Tab {
            id,
            url: target.clone(),
            title: String::new(),
            progress: 10,
            loading: true,
            loaded: true,
            can_back: false,
            can_forward: false,
            incognito,
            desktop_mode: desktop,
            opener_tab_id,
            blocked_count: 0,
            ssl: None,
            thumb_gen: 0,
        });
        self.active_tab = self.tabs.len() - 1;
        self.screen = Screen::Browsing;
        self.overlay = Overlay::None;
        self.exit_special_bottom_mode();
        self.cmds.push(AppCmd::CreateWebView {
            tab_id: id,
            incognito,
            desktop,
            url: target,
        });
        self.cmds.push(AppCmd::SwitchWebView { tab_id: id });
        self.save_session_snapshot();
        self.sync_webview_layout();
    }

    pub fn switch_to_tab(&mut self, idx: usize) {
        if idx >= self.tabs.len() {
            return;
        }
        self.exit_special_bottom_mode();
        self.active_video = None;
        self.active_tab = idx;
        self.screen = Screen::Browsing;
        self.overlay = Overlay::None;
        self.ensure_tab_loaded(idx);
        let id = self.tabs[idx].id;
        self.cmds.push(AppCmd::SwitchWebView { tab_id: id });
        self.sync_webview_layout();
        self.save_session_snapshot();
    }

    pub fn close_tab(&mut self, idx: usize) {
        if idx >= self.tabs.len() {
            return;
        }
        let was_active = idx == self.active_tab;
        let removed = self.tabs.remove(idx);
        self.cmds.push(AppCmd::CloseWebView { tab_id: removed.id });
        if self.tabs.is_empty() {
            let hp = self.store.settings.homepage.clone();
            self.open_new_tab(hp, false);
            return;
        }
        if was_active {
            if let Some(opener_idx) = removed
                .opener_tab_id
                .and_then(|oid| self.tabs.iter().position(|t| t.id == oid))
            {
                self.active_tab = opener_idx;
            } else if self.active_tab >= self.tabs.len() {
                self.active_tab = self.tabs.len() - 1;
            }
        } else if idx < self.active_tab {
            self.active_tab -= 1;
        } else if self.active_tab >= self.tabs.len() {
            self.active_tab = self.tabs.len() - 1;
        }
        let cur = self.active_tab;
        self.ensure_tab_loaded(cur);
        let id = self.tabs[cur].id;
        self.cmds.push(AppCmd::SwitchWebView { tab_id: id });
        if self.screen == Screen::Tabs {
            let d = self.density;
            let hb = self.header_bottom();
            let pad = 12.0 * d;
            let gap = 10.0 * d;
            let card_w = ((self.width - pad * 2.0 - gap) / 2.0).max(1.0);
            let card_h = card_w * 1.18;
            let rows = self.tabs.len().div_ceil(2);
            let total_h = pad * 2.0 + rows as f32 * (card_h + gap);
            let view_h = (self.height - hb - self.bot_ins).max(1.0);
            self.max_scroll = (total_h - view_h).max(0.0);
            self.scroll_y = self.scroll_y.clamp(0.0, self.max_scroll);
        }
        self.save_session_snapshot();
    }

    pub fn close_all_tabs(&mut self) {
        let ids: Vec<u64> = self.tabs.drain(..).map(|t| t.id).collect();
        for id in ids {
            self.cmds.push(AppCmd::CloseWebView { tab_id: id });
        }
        let hp = self.store.settings.homepage.clone();
        self.open_new_tab(hp, false);
        self.toast("All tabs closed");
    }

    pub fn navigate_active(&mut self, raw_input: &str) {
        let trimmed = raw_input.trim();
        if trimmed.starts_with("magnet:") {
            self.close_url_edit();
            self.start_magnet_torrent(trimmed.to_string());
            return;
        }
        if is_torrent_url(trimmed) {
            self.close_url_edit();
            self.start_torrent_url(trimmed.to_string());
            return;
        }
        if is_hls_playlist_url(trimmed) {
            self.close_url_edit();
            let title = crate::url::filename_from_url(trimmed);
            self.open_embedded_player(title, trimmed.to_string(), trimmed.to_string(), 0, false);
            return;
        }
        let url = resolve_input(
            trimmed,
            self.store.settings.search_engine,
            &self.store.settings.homepage,
        );
        self.close_url_edit();
        self.end_element_picker();
        // The old page's video must not be offered on the new one
        self.active_video = None;
        if let Some(tab) = self.active_mut() {
            let id = tab.id;
            let was_loaded = tab.loaded;
            let incognito = tab.incognito;
            let desktop = tab.desktop_mode;
            tab.url = url.clone();
            tab.loading = true;
            tab.loaded = true;
            tab.progress = 10;
            tab.blocked_count = 0;
            if was_loaded {
                self.cmds.push(AppCmd::LoadUrl { tab_id: id, url });
            } else {
                self.cmds.push(AppCmd::CreateWebView { tab_id: id, incognito, desktop, url });
                self.cmds.push(AppCmd::SwitchWebView { tab_id: id });
            }
        } else {
            self.open_new_tab(url, false);
        }
    }

    pub fn open_url_edit(&mut self) {
        let cur_url = self.active().map(|t| t.url.clone()).unwrap_or_default();
        self.url_draft = if cur_url == "about:blank" { String::new() } else { cur_url };
        self.remote_suggestions.clear();
        self.rebuild_suggestions();
        self.screen = Screen::UrlEdit;
        self.overlay = Overlay::None;
        self.scroll_y = 0.0;
        self.fling_vel = 0.0;
        self.sync_webview_layout();
        let d = self.density;
        self.cmds.push(AppCmd::ShowUrlInput {
            show: true,
            initial_text: self.url_draft.clone(),
            select_all: true,
            top_px: (self.top_ins + 4.0 * d).round() as i32,
            height_px: ((TOP_BAR_DP - 8.0) * d).round() as i32,
            left_px: (46.0 * d).round() as i32,
            right_px: (46.0 * d).round() as i32,
        });
    }

    pub fn close_url_edit(&mut self) {
        if self.screen == Screen::UrlEdit {
            self.screen = Screen::Browsing;
            self.cmds.push(AppCmd::ShowUrlInput {
                show: false,
                initial_text: String::new(),
                select_all: false,
                top_px: 0,
                height_px: 0,
                left_px: 0,
                right_px: 0,
            });
            self.sync_webview_layout();
        }
    }

    pub fn on_url_text_changed(&mut self, text: String) {
        self.url_draft = text.clone();
        self.rebuild_suggestions();
        if text.trim().len() >= 2 && !crate::url::looks_like_url(&text) {
            if let Some(url) = self.store.settings.search_engine.suggest_url(&text) {
                self.cmds.push(AppCmd::FetchSuggestions { query: text, engine_url: url });
            }
        } else {
            self.remote_suggestions.clear();
            self.rebuild_suggestions();
        }
    }

    pub fn on_remote_suggestions(&mut self, query: &str, items: Vec<String>) {
        if self.url_draft.trim() == query.trim() {
            self.remote_suggestions = items;
            self.rebuild_suggestions();
        }
    }

    fn rebuild_suggestions(&mut self) {
        self.suggestions = build_suggestions(
            &self.url_draft,
            self.store.settings.search_engine,
            &self.store.bookmarks,
            &self.store.history,
            &self.remote_suggestions,
        );
    }

    pub fn open_screen(&mut self, scr: Screen) {
        self.close_url_edit();
        if scr == Screen::Tabs {
            if let Some(tab) = self.active() {
                self.cmds.push(AppCmd::CaptureTabThumb(tab.id));
            }
        }
        if scr == Screen::Downloads && self.download_tab == DownloadTab::Torrents {
            self.cmds.push(AppCmd::TorrentEnsureStarted);
        }
        self.screen = scr;
        self.overlay = Overlay::None;
        self.scroll_y = 0.0;
        self.fling_vel = 0.0;
        if scr == Screen::Tabs {
            self.scroll_to_active_tab();
        }
        self.sync_webview_layout();
    }

    pub fn scroll_to_active_tab(&mut self) {
        let d = self.density;
        let w = self.width;
        let h = self.height;
        let hb = self.header_bottom();
        let pad = 12.0 * d;
        let gap = 10.0 * d;
        let card_w = ((w - pad * 2.0 - gap) / 2.0).max(1.0);
        let card_h = card_w * 1.18;
        let rows = self.tabs.len().div_ceil(2);
        let total_h = pad * 2.0 + rows as f32 * (card_h + gap);
        let view_h = (h - hb - self.bot_ins).max(1.0);
        self.max_scroll = (total_h - view_h).max(0.0);
        let active_row = self.active_tab / 2;
        let row_center = pad + active_row as f32 * (card_h + gap) + card_h * 0.5;
        self.scroll_y = (row_center - view_h * 0.5).clamp(0.0, self.max_scroll);
    }

    pub fn return_to_browsing(&mut self) {
        self.close_url_edit();
        self.screen = Screen::Browsing;
        self.overlay = Overlay::None;
        self.scroll_y = 0.0;
        self.fling_vel = 0.0;
        let idx = self.active_tab;
        if self.ensure_tab_loaded(idx) {
            if let Some(tab) = self.active() {
                self.cmds.push(AppCmd::SwitchWebView { tab_id: tab.id });
            }
        }
        self.sync_webview_layout();
    }

    pub fn enter_find_in_page(&mut self) {
        self.overlay = Overlay::None;
        self.screen = Screen::Browsing;
        self.exit_special_bottom_mode();
        self.bottom_mode = BottomMode::FindInPage { query: String::new(), active: 0, total: 0 };
        self.sync_webview_layout();
        let d = self.density;
        self.cmds.push(AppCmd::ShowFindInput {
            show: true,
            initial_text: String::new(),
            top_px: (self.top_ins + 4.0 * d).round() as i32,
            height_px: ((TOP_BAR_DP - 8.0) * d).round() as i32,
            left_px: (10.0 * d).round() as i32,
            right_px: (192.0 * d).round() as i32,
        });
    }

    pub fn enter_element_picker(&mut self) {
        self.overlay = Overlay::None;
        self.screen = Screen::Browsing;
        self.exit_special_bottom_mode();
        if let Some(tab) = self.active() {
            let id = tab.id;
            self.bottom_mode = BottomMode::ElementPicker {
                label: "Tap any element to select".into(),
                has_selection: false,
            };
            self.cmds.push(AppCmd::StartElementPicker(id));
            self.toast("Element picker active");
        }
        self.sync_webview_layout();
    }

    /// The picker blocks page loads while it is on, so end it before loading anything the user asked for.
    fn end_element_picker(&mut self) {
        if matches!(self.bottom_mode, BottomMode::ElementPicker { .. }) {
            self.exit_special_bottom_mode();
        }
    }

    pub fn exit_special_bottom_mode(&mut self) {
        let prev = std::mem::replace(&mut self.bottom_mode, BottomMode::Nav);
        let tab_id = self.active().map(|t| t.id);
        match prev {
            BottomMode::Nav => {}
            BottomMode::FindInPage { .. } => {
                self.cmds.push(AppCmd::ShowFindInput {
                    show: false,
                    initial_text: String::new(),
                    top_px: 0,
                    height_px: 0,
                    left_px: 0,
                    right_px: 0,
                });
                if let Some(id) = tab_id {
                    self.cmds.push(AppCmd::ClearFind(id));
                }
            }
            BottomMode::ElementPicker { .. } => {
                if let Some(id) = tab_id {
                    self.cmds.push(AppCmd::StopElementPicker(id));
                }
            }
        }
    }

    pub fn on_find_query_changed(&mut self, query: String) {
        if let BottomMode::FindInPage { query: q, active, total } = &mut self.bottom_mode {
            *q = query.clone();
            if query.is_empty() {
                *active = 0;
                *total = 0;
            }
        }
        if let Some(tab) = self.active() {
            self.cmds.push(AppCmd::FindInPage { tab_id: tab.id, query });
        }
    }

    pub fn on_find_results(&mut self, active_idx: i32, total_count: i32) {
        if let BottomMode::FindInPage { active, total, .. } = &mut self.bottom_mode {
            *active = if total_count > 0 { active_idx + 1 } else { 0 };
            *total = total_count;
        }
    }

    pub fn on_picker_selection(&mut self, label: String) {
        if let BottomMode::ElementPicker { label: cur, has_selection } = &mut self.bottom_mode {
            if label.trim().is_empty() {
                *cur = "Tap any element to select".into();
                *has_selection = false;
            } else {
                *cur = label;
                *has_selection = true;
            }
        }
    }

    pub fn on_picker_committed(&mut self, selector: String) {
        let url = self.active().map(|t| t.url.clone()).unwrap_or_default();
        let tab_id = self.active().map(|t| t.id);
        self.exit_special_bottom_mode();
        let host = extract_host(&url);
        if selector.trim().is_empty() || host.is_empty() {
            self.toast("No element selected");
            return;
        }
        if self.store.add_element_rule(&host, &selector) {
            self.store.sync_element_rules_to_engine();
            self.cmds.push(AppCmd::SaveStore);
            if let Some(id) = tab_id {
                let css = jellyblock::ELEMENT_RULES.hide_css(&url);
                if !css.is_empty() {
                    self.cmds.push(AppCmd::InjectHideCss { tab_id: id, css });
                }
            }
            self.toast(format!("Hidden on {host}"));
        } else {
            self.toast("Rule already saved");
        }
    }

    pub fn on_page_started(&mut self, tab_id: u64, url: String) {
        let mut changed = false;
        if let Some(tab) = self.tab_by_id_mut(tab_id) {
            if tab.url != url {
                tab.blocked_count = 0;
                changed = true;
            }
            tab.url = url;
            tab.loading = true;
            tab.progress = 12;
        }
        if changed && self.active_video.as_ref().is_some_and(|v| v.tab_id == tab_id) {
            self.active_video = None;
        }
    }

    pub fn on_history_updated(&mut self, tab_id: u64, url: String, can_back: bool, can_forward: bool) {
        if let Some(tab) = self.tab_by_id_mut(tab_id) {
            let save = tab.url != url && !tab.incognito;
            tab.url = url;
            tab.can_back = can_back;
            tab.can_forward = can_forward;
            if save {
                self.save_session_snapshot();
            }
        }
    }

    pub fn on_page_progress(&mut self, tab_id: u64, progress: i32) {
        if let Some(tab) = self.tab_by_id_mut(tab_id) {
            tab.progress = progress.clamp(0, 100);
            if progress >= 100 {
                tab.loading = false;
            }
        }
    }

    pub fn on_page_finished(
        &mut self,
        tab_id: u64,
        url: String,
        title: String,
        can_back: bool,
        can_forward: bool,
        ssl: Option<SslInfo>,
        now_ms: u64,
    ) {
        let mut is_incognito = false;
        if let Some(tab) = self.tab_by_id_mut(tab_id) {
            tab.url = url.clone();
            if !title.is_empty() {
                tab.title = title.clone();
            }
            tab.loading = false;
            tab.progress = 100;
            tab.can_back = can_back;
            tab.can_forward = can_forward;
            tab.ssl = ssl;
            is_incognito = tab.incognito;
        }
        if !is_incognito {
            self.store.record_history(&title, &url, now_ms);
            self.save_session_snapshot();
        }
        if self.store.settings.adblock_enabled {
            let css = jellyblock::ELEMENT_RULES.hide_css(&url);
            if !css.is_empty() {
                self.cmds.push(AppCmd::InjectHideCss { tab_id, css });
            }
        }
    }

    pub fn on_page_title(&mut self, tab_id: u64, title: String) {
        if let Some(tab) = self.tab_by_id_mut(tab_id) {
            tab.title = title;
        }
    }

    pub fn on_ad_blocked(&mut self, tab_id: u64) {
        if let Some(tab) = self.tab_by_id_mut(tab_id) {
            tab.blocked_count = tab.blocked_count.saturating_add(1);
        }
        self.store.total_blocked = self.store.total_blocked.saturating_add(1);
    }

    pub fn on_download_requested(&mut self, url: String, filename: String, mime: String, now_ms: u64, blob_token: u64) {
        if blob_token == 0 {
            if url.starts_with("magnet:") {
                self.start_magnet_torrent(url);
                return;
            }
            if is_hls_playlist_url(&url) || mime.eq_ignore_ascii_case("application/vnd.apple.mpegurl")
                || mime.eq_ignore_ascii_case("application/x-mpegurl")
            {
                let title = if filename.trim().is_empty() {
                    crate::url::filename_from_url(&url)
                } else {
                    filename
                };
                self.open_embedded_player(title, url.clone(), url, 0, false);
                return;
            }
            if mime.eq_ignore_ascii_case("application/x-bittorrent")
                || filename.to_ascii_lowercase().ends_with(".torrent")
                || url.split(['?', '#']).next().unwrap_or("").to_ascii_lowercase().ends_with(".torrent")
            {
                self.start_torrent_url(url);
                return;
            }
        }
        let id = self.store.alloc_id();
        let clean_name = if filename.trim().is_empty() {
            crate::url::filename_from_url(&url)
        } else {
            filename
        };
        self.store.upsert_download(DownloadItem {
            id,
            filename: clean_name.clone(),
            url: url.clone(),
            path: String::new(),
            mime: mime.clone(),
            total_bytes: 0,
            done_bytes: 0,
            status: DownloadStatus::Active,
            started_ms: now_ms,
            error: None,
        });
        self.cmds.push(AppCmd::SaveStore);
        self.cmds.push(AppCmd::StartDownload { id, url, filename: clean_name.clone(), mime, blob_token });
        self.toast(format!("Downloading {clean_name}"));
    }

    pub fn on_download_progress(&mut self, id: u64, done: u64, total: u64, path: String, status: DownloadStatus, err: Option<String>) {
        if let Some(d) = self.store.downloads.iter_mut().find(|d| d.id == id) {
            d.done_bytes = done;
            d.total_bytes = total;
            if !path.is_empty() {
                d.path = path;
            }
            d.status = status;
            d.error = err;
            if status == DownloadStatus::Done {
                let name = d.filename.clone();
                self.toast(format!("Saved {name}"));
            } else if status == DownloadStatus::Failed {
                self.toast("Download failed");
            }
            if status != DownloadStatus::Active {
                self.cmds.push(AppCmd::SaveStore);
            }
        }
        if status != DownloadStatus::Active {
            self.cmds.push(AppCmd::ForgetManagedDownload(id));
        }
    }

    pub fn on_dialog_result(&mut self, kind: i32, a: String, b: String, now_ms: u64) {
        match kind {
            DIALOG_HOMEPAGE => {
                let hp = resolve_input(&a, self.store.settings.search_engine, "https://duckduckgo.com");
                self.store.settings.homepage = hp;
                self.cmds.push(AppCmd::SaveStore);
                self.toast("Homepage updated");
            }
            DIALOG_ADD_BOOKMARK => {
                let url = resolve_input(&b, self.store.settings.search_engine, &self.store.settings.homepage);
                self.store.add_or_update_bookmark(None, &a, &url, now_ms);
                self.cmds.push(AppCmd::SaveStore);
                self.toast("Bookmark added");
            }
            DIALOG_EDIT_BOOKMARK => {
                let url = resolve_input(&b, self.store.settings.search_engine, &self.store.settings.homepage);
                let id = self.editing_bookmark_id.take();
                self.store.add_or_update_bookmark(id, &a, &url, now_ms);
                self.cmds.push(AppCmd::SaveStore);
                self.toast("Bookmark updated");
            }
            DIALOG_ADD_BLOCKLIST => {
                if self.store.add_custom_list(&a, &b) {
                    self.cmds.push(AppCmd::SaveStore);
                    self.blocklist_updating = true;
                    self.cmds.push(AppCmd::UpdateBlockLists);
                    self.toast("Filter list added, updating...");
                } else {
                    self.toast("Invalid or duplicate filter URL");
                }
            }
            DIALOG_ADD_MAGNET => {
                let uri = a.trim().to_string();
                if uri.starts_with("magnet:") {
                    self.start_magnet_torrent(uri);
                } else if uri.starts_with("http://") || uri.starts_with("https://") {
                    self.start_torrent_url(uri);
                } else {
                    self.toast("Enter a magnet: or .torrent URL");
                }
            }
            _ => {}
        }
    }

    pub fn save_session_snapshot(&mut self) {
        // Private tabs are not saved, so positions count only the tabs that are
        let saved_ids: Vec<u64> = self.tabs.iter().filter(|t| !t.incognito).map(|t| t.id).collect();
        let mut saved = Vec::new();
        let mut active_saved = 0usize;
        for (i, t) in self.tabs.iter().enumerate() {
            if !t.incognito {
                if i == self.active_tab {
                    active_saved = saved.len();
                }
                saved.push(SavedTab {
                    url: t.url.clone(),
                    title: t.title.clone(),
                    desktop_mode: t.desktop_mode,
                    opener: t.opener_tab_id.and_then(|op| saved_ids.iter().position(|id| *id == op)),
                });
            }
        }
        self.store.saved_tabs = saved;
        self.store.saved_active_tab = active_saved;
        self.cmds.push(AppCmd::SaveStore);
    }

    /// Whether back does anything on the browsing screen; mirrors `handle_back`.
    pub fn can_go_back(&self) -> bool {
        if self.bottom_mode != BottomMode::Nav {
            return true;
        }
        self.active().is_some_and(|tab| {
            tab.can_back
                || tab
                    .opener_tab_id
                    .is_some_and(|op| op != tab.id && self.tabs.iter().any(|t| t.id == op))
        })
    }

    pub fn handle_back(&mut self) {
        if self.overlay != Overlay::None {
            self.overlay = Overlay::None;
            self.sync_webview_layout();
            return;
        }
        if self.screen == Screen::VideoPlayer {
            if self.player.queue_drawer_open {
                self.player.queue_drawer_open = false;
                self.player.show_hud();
                return;
            }
            if self.player.locked {
                self.player.show_hud();
                return;
            }
            self.close_embedded_player();
            return;
        }
        if self.screen == Screen::UrlEdit {
            self.close_url_edit();
            return;
        }
        if self.screen != Screen::Browsing {
            self.return_to_browsing();
            return;
        }
        if self.bottom_mode != BottomMode::Nav {
            self.exit_special_bottom_mode();
            return;
        }
        if let Some(tab) = self.active().cloned() {
            if tab.can_back {
                self.cmds.push(AppCmd::GoBack(tab.id));
                return;
            }
            if let Some(opener_id) = tab.opener_tab_id {
                if self.tabs.iter().any(|t| t.id == opener_id && t.id != tab.id) {
                    let cur_idx = self.active_tab;
                    let removed = self.tabs.remove(cur_idx);
                    self.cmds.push(AppCmd::CloseWebView { tab_id: removed.id });
                    if let Some(opener_idx) = self.tabs.iter().position(|t| t.id == opener_id) {
                        self.switch_to_tab(opener_idx);
                        return;
                    }
                }
            }
        }
        self.cmds.push(AppCmd::ExitApp);
    }

    pub fn needs_scroll_frame(&self) -> bool {
        self.fling_vel.abs() > 12.0
    }

    pub fn step_scroll(&mut self) {
        let now = Instant::now();
        let dt = (now - self.last_frame).as_secs_f32().clamp(0.001, 0.05);
        self.last_frame = now;
        if self.fling_vel.abs() > 12.0 && !self.touch.active {
            self.scroll_y = (self.scroll_y - self.fling_vel * dt).clamp(0.0, self.max_scroll.max(0.0));
            self.fling_vel *= (-4.8 * dt).exp();
            if self.scroll_y <= 0.0 || self.scroll_y >= self.max_scroll {
                self.fling_vel = 0.0;
            }
        } else if !self.touch.active {
            self.fling_vel = 0.0;
        }
    }

    pub fn on_touch(&mut self, kind: i32, x: f32, y: f32, now_ms: u64) {
        if self.screen == Screen::VideoPlayer && self.overlay == Overlay::None {
            self.on_player_touch(kind, x, y);
            return;
        }
        let d = self.density;
        let now = Instant::now();
        match kind {
            0 => {
                self.touch = TouchTrack {
                    active: true,
                    start_x: x,
                    start_y: y,
                    last_y: y,
                    last_t: now,
                    dragging: false,
                    vel_y: 0.0,
                };
                self.fling_vel = 0.0;
            }
            1 => {
                if !self.touch.active {
                    return;
                }
                let dy = y - self.touch.last_y;
                let total_move = (x - self.touch.start_x).hypot(y - self.touch.start_y);
                if total_move > 10.0 * d && ((self.screen != Screen::Browsing && self.overlay == Overlay::None) || self.overlay == Overlay::Menu) {
                    self.touch.dragging = true;
                }
                if self.touch.dragging {
                    let dt = (now - self.touch.last_t).as_secs_f32().max(0.004);
                    self.scroll_y = (self.scroll_y - dy).clamp(0.0, self.max_scroll.max(0.0));
                    self.touch.vel_y = dy / dt;
                }
                self.touch.last_y = y;
                self.touch.last_t = now;
            }
            2 => {
                if !self.touch.active {
                    return;
                }
                let was_drag = self.touch.dragging;
                let vel = self.touch.vel_y;
                self.touch.active = false;
                self.touch.dragging = false;
                if was_drag {
                    self.fling_vel = vel.clamp(-6000.0, 6000.0);
                    self.last_frame = now;
                } else {
                    self.handle_tap(x, y, now_ms);
                }
            }
            _ => {
                self.touch.active = false;
                self.touch.dragging = false;
            }
        }
    }

    fn handle_tap(&mut self, x: f32, y: f32, now_ms: u64) {
        if self.overlay != Overlay::None {
            self.handle_overlay_tap(x, y, now_ms);
            return;
        }
        match self.screen {
            Screen::Browsing => self.handle_browsing_tap(x, y, now_ms),
            Screen::UrlEdit => self.handle_url_edit_tap(x, y),
            Screen::Tabs => self.handle_tabs_tap(x, y),
            Screen::Bookmarks => self.handle_bookmarks_tap(x, y),
            Screen::History => self.handle_history_tap(x, y),
            Screen::Downloads => self.handle_downloads_tap(x, y),
            Screen::Adblock => self.handle_adblock_tap(x, y),
            Screen::Settings => self.handle_settings_tap(x, y),
            Screen::VideoPlayer => {}
        }
    }

    fn on_player_touch(&mut self, kind: i32, x: f32, y: f32) {
        let d = self.density;
        let w = self.width;
        let h = self.height;
        let top_h = self.top_ins + 56.0 * d;
        let scrub_y = h - self.bot_ins - 64.0 * d;
        let scrub_left = 64.0 * d;
        let scrub_right = w - 64.0 * d;
        let bot_bar_y = h - self.bot_ins - 44.0 * d;

        if self.player.queue_drawer_open {
            if kind == 2 {
                let dw = (300.0 * d).min(w * 0.84);
                let dx = w - dw;
                if x < dx {
                    self.player.queue_drawer_open = false;
                    self.player.show_hud();
                    return;
                }
                let list_top = self.top_ins + 52.0 * d;
                let row_h = 48.0 * d;
                if y >= list_top {
                    let row = ((y - list_top) / row_h).floor() as usize;
                    if row < self.player.queue.len() {
                        if self.player.queue_is_saved_playlist && x >= w - 44.0 * d {
                            let removed = self.player.queue.remove(row);
                            self.store.video_playlist.retain(|v| v.page_url != removed.page_url || v.title != removed.title);
                            self.cmds.push(AppCmd::SaveStore);
                            if self.player.queue_index >= self.player.queue.len() && !self.player.queue.is_empty() {
                                self.player.queue_index = self.player.queue.len() - 1;
                            }
                            self.player.flash("Removed from playlist");
                        } else {
                            let from_dl = self.player.return_to_downloads;
                            self.player.queue_drawer_open = false;
                            self.player_play_queue_index(row, from_dl);
                        }
                    }
                }
            }
            return;
        }

        match kind {
            0 => {
                // DOWN
                self.player.gesture_start_x = x;
                self.player.gesture_start_y = y;
                self.player.gesture = PlayerGesture::None;
                if !self.player.locked && self.player.hud_visible && y >= scrub_y - 20.0 * d && y <= scrub_y + 20.0 * d
                    && x >= scrub_left - 12.0 * d && x <= scrub_right + 12.0 * d && self.player.dur_ms > 0
                {
                    self.player.gesture = PlayerGesture::ScrubBar;
                    let t = ((x - scrub_left) / (scrub_right - scrub_left).max(1.0)).clamp(0.0, 1.0);
                    let pos = (t as f64 * self.player.dur_ms as f64) as i64;
                    self.player.pos_ms = pos;
                    self.player.completed = false;
                    self.player.gesture_seek_target = pos;
                    self.player.show_hud();
                }
            }
            1 => {
                // MOVE
                if self.player.locked {
                    return;
                }
                let dx = x - self.player.gesture_start_x;
                let dy = y - self.player.gesture_start_y;
                if self.player.gesture == PlayerGesture::None && dx.hypot(dy) > 14.0 * d {
                    if dx.abs() > dy.abs() * 1.25 && self.player.dur_ms > 0 {
                        self.player.gesture = PlayerGesture::HorizontalSeek;
                        self.player.gesture_base_pos = self.player.pos_ms;
                        self.player.gesture_seek_target = self.player.pos_ms;
                    } else if self.player.gesture_start_x < w * 0.5 {
                        self.player.gesture = PlayerGesture::Brightness;
                        self.player.gesture_base_val = self.player.brightness;
                    } else {
                        self.player.gesture = PlayerGesture::Volume;
                        self.player.gesture_base_val = self.player.volume;
                    }
                }
                match self.player.gesture {
                    PlayerGesture::ScrubBar => {
                        let t = ((x - scrub_left) / (scrub_right - scrub_left).max(1.0)).clamp(0.0, 1.0);
                        let pos = (t as f64 * self.player.dur_ms as f64) as i64;
                        self.player.pos_ms = pos;
                        self.player.completed = false;
                        self.player.gesture_seek_target = pos;
                        self.player.show_hud();
                    }
                    PlayerGesture::Brightness => {
                        let delta = -dy / (h * 0.55).max(1.0);
                        let nv = (self.player.gesture_base_val + delta).clamp(0.02, 1.0);
                        self.player.brightness = nv;
                        self.player.flash(format!("Brightness {}%", (nv * 100.0).round() as i32));
                        self.cmds.push(AppCmd::PlayerSetBrightness(nv));
                    }
                    PlayerGesture::Volume => {
                        let delta = -dy / (h * 0.55).max(1.0);
                        let nv = (self.player.gesture_base_val + delta).clamp(0.0, 1.0);
                        self.player.volume = nv;
                        self.player.flash(format!("Volume {}%", (nv * 100.0).round() as i32));
                        self.cmds.push(AppCmd::PlayerSetVolume(nv));
                    }
                    PlayerGesture::HorizontalSeek => {
                        let delta_ms = ((dx / w.max(1.0)) * 90_000.0) as i64;
                        let target = (self.player.gesture_base_pos + delta_ms).clamp(0, self.player.dur_ms.max(0));
                        self.player.gesture_seek_target = target;
                        self.player.pos_ms = target;
                        self.player.completed = false;
                        let sign = if delta_ms >= 0 { "+" } else { "-" };
                        self.player.flash(format!("{} ({}{}s)", format_time_ms(target), sign, (delta_ms.abs() / 1000)));
                    }
                    PlayerGesture::None => {}
                }
            }
            2 => {
                // UP
                match self.player.gesture {
                    PlayerGesture::ScrubBar | PlayerGesture::HorizontalSeek => {
                        let target = self.player.gesture_seek_target;
                        self.player.gesture = PlayerGesture::None;
                        self.emit_player_seek(target);
                        self.player.show_hud();
                        return;
                    }
                    PlayerGesture::Brightness | PlayerGesture::Volume => {
                        self.player.gesture = PlayerGesture::None;
                        return;
                    }
                    PlayerGesture::None => {}
                }

                // Tap handling
                if self.player.locked {
                    if self.player.hud_visible && y >= self.top_ins && y <= top_h && x >= w - 120.0 * d {
                        self.player.locked = false;
                        self.player.flash("Unlocked");
                        self.player.show_hud();
                    } else {
                        self.player.show_hud();
                    }
                    return;
                }

                if self.player.hud_visible {
                    // Top HUD bar: [<-] Title [LCK]
                    if y >= self.top_ins && y <= top_h {
                        if x < 52.0 * d {
                            self.close_embedded_player();
                        } else if x >= w - 62.0 * d {
                            self.player.locked = true;
                            self.player.flash("Locked");
                            self.player.show_hud();
                        } else {
                            self.player.show_hud();
                        }
                        return;
                    }

                    // Bottom 5-slot HUD action bar: [1.0x] [FIT] [RPT] [ROT] [LIST]
                    if y >= bot_bar_y && y <= h - self.bot_ins {
                        let slot = ((x / w) * 5.0).floor().clamp(0.0, 4.0) as usize;
                        match slot {
                            0 => {
                                let sp = self.player.next_speed();
                                self.emit_player_speed(sp);
                            }
                            1 => {
                                self.player.aspect = self.player.aspect.next();
                                let lbl = self.player.aspect.label();
                                self.player.flash(lbl);
                                if let Some(tid) = self.player.web_tab_id {
                                    let fill = matches!(self.player.aspect, crate::player::AspectMode::Fill);
                                    self.cmds.push(AppCmd::VideoCmd {
                                        tab_id: tid,
                                        cmd_json: format!(r#"{{"cmd":"fit","fill":{fill}}}"#),
                                    });
                                }
                            }
                            2 => {
                                self.player.repeat_mode = self.player.repeat_mode.next();
                                let lbl = self.player.repeat_mode.toast_label();
                                self.player.flash(lbl);
                            }
                            3 => {
                                self.cmds.push(AppCmd::PlayerToggleRotate);
                            }
                            _ => {
                                if self.player.queue.is_empty() && !self.store.video_playlist.is_empty() {
                                    self.player.queue = self.store.video_playlist.clone();
                                    self.player.queue_is_saved_playlist = true;
                                }
                                self.player.queue_drawer_open = true;
                            }
                        }
                        self.player.show_hud();
                        return;
                    }

                    // Center transport controls: [|<] [-10s] [PLAY/PAUSE/REPLAY] [+10s] [>|]
                    let cy = h * 0.5;
                    let has_queue = self.player.queue.len() > 1;
                    let seek_off = if has_queue { 86.0 * d } else { 100.0 * d };
                    let seek_rad = if has_queue { 30.0 * d } else { 42.0 * d };
                    if (y - cy).abs() <= 46.0 * d {
                        let cx = w * 0.5;
                        if (x - cx).abs() <= 40.0 * d {
                            if self.player.completed {
                                self.player_replay();
                            } else {
                                self.emit_player_toggle();
                                self.player.show_hud();
                            }
                            return;
                        } else if (x - (cx - seek_off)).abs() <= seek_rad {
                            self.player.completed = false;
                            self.player.flash("-10s");
                            self.emit_player_skip(-10);
                            self.player.show_hud();
                            return;
                        } else if (x - (cx + seek_off)).abs() <= seek_rad {
                            self.player.completed = false;
                            self.player.flash("+10s");
                            self.emit_player_skip(10);
                            self.player.show_hud();
                            return;
                        } else if has_queue && (x - (cx - 146.0 * d)).abs() <= 30.0 * d {
                            self.player_play_prev();
                            return;
                        } else if has_queue && (x - (cx + 146.0 * d)).abs() <= 30.0 * d {
                            self.player_play_next(false);
                            return;
                        }
                    }
                }

                // Double-tap left/right for -10s / +10s
                let now = Instant::now();
                if let Some((prev_t, prev_x)) = self.player.last_tap {
                    if now.duration_since(prev_t) < Duration::from_millis(320) && (x - prev_x).abs() < 90.0 * d {
                        self.player.last_tap = None;
                        if x < w * 0.42 {
                            self.player.completed = false;
                            self.player.flash("-10s");
                            self.emit_player_skip(-10);
                            return;
                        } else if x > w * 0.58 {
                            self.player.completed = false;
                            self.player.flash("+10s");
                            self.emit_player_skip(10);
                            return;
                        }
                    }
                }
                self.player.last_tap = Some((now, x));
                if self.player.hud_visible {
                    self.player.hud_visible = false;
                } else {
                    self.player.show_hud();
                }
            }
            _ => {
                self.player.gesture = PlayerGesture::None;
            }
        }
    }

    fn handle_browsing_tap(&mut self, x: f32, y: f32, _now_ms: u64) {
        let d = self.density;
        let w = self.width;
        let top_b = self.top_bar_bottom();
        let bot_t = self.bot_bar_top();

        if y >= self.top_ins && y <= top_b {
            if matches!(self.bottom_mode, BottomMode::FindInPage { .. }) {
                let Some(tab_id) = self.active().map(|t| t.id) else { return };
                if x >= w - 48.0 * d {
                    self.exit_special_bottom_mode();
                } else if x >= w - 92.0 * d {
                    self.cmds.push(AppCmd::FindNext { tab_id, forward: true });
                } else if x >= w - 136.0 * d {
                    self.cmds.push(AppCmd::FindNext { tab_id, forward: false });
                }
                return;
            }
            // Early-Chrome toolbar: [Back 44dp, iOS only] [Omnibox (Lock icon on left | URL text)] [Tabs 48dp] [⋮ 48dp]
            let back_w = self.back_btn_width_px();
            if x < back_w {
                if self.can_go_back() {
                    self.handle_back();
                }
            } else if x >= w - 48.0 * d {
                self.scroll_y = 0.0;
                self.fling_vel = 0.0;
                self.overlay = Overlay::Menu;
                self.sync_webview_layout();
            } else if x >= w - 96.0 * d {
                self.open_screen(Screen::Tabs);
            } else if x < back_w + 46.0 * d {
                self.overlay = Overlay::SslInfo;
                self.sync_webview_layout();
            } else {
                self.open_url_edit();
            }
            return;
        }

        // Bottom bar ONLY exists during Element Picker (zero bottom chrome during normal browsing!)
        if let BottomMode::ElementPicker { has_selection, .. } = self.bottom_mode.clone() {
            if y >= bot_t && y <= self.height - self.bot_ins {
                let Some(tab_id) = self.active().map(|t| t.id) else { return };
                if x >= w - 52.0 * d {
                    self.exit_special_bottom_mode();
                } else if x >= w - 124.0 * d {
                    if has_selection {
                        self.cmds.push(AppCmd::PickerCommit(tab_id));
                    } else {
                        self.toast("Tap an element on the page first");
                    }
                } else if x >= w - 168.0 * d {
                    self.cmds.push(AppCmd::PickerBigger(tab_id));
                } else if x >= w - 212.0 * d {
                    self.cmds.push(AppCmd::PickerSmaller(tab_id));
                }
            }
        }
    }

    fn handle_url_edit_tap(&mut self, x: f32, y: f32) {
        let d = self.density;
        let w = self.width;
        let top_b = self.top_bar_bottom();

        if y >= self.top_ins && y <= top_b {
            if x < 46.0 * d {
                self.close_url_edit();
            } else if x >= w - 46.0 * d {
                let draft = self.url_draft.clone();
                if !draft.trim().is_empty() {
                    self.navigate_active(&draft);
                } else {
                    self.close_url_edit();
                }
            }
            return;
        }

        let strip_h = 38.0 * d;
        if y > top_b && y <= top_b + strip_h {
            self.store.settings.search_engine = self.store.settings.search_engine.next();
            self.rebuild_suggestions();
            self.cmds.push(AppCmd::SaveStore);
            return;
        }

        let list_top = top_b + strip_h;
        let row_h = 56.0 * d;
        if y > list_top {
            let idx = ((y - list_top + self.scroll_y) / row_h).floor() as isize;
            if idx >= 0 && (idx as usize) < self.suggestions.len() {
                let target = self.suggestions[idx as usize].target_url.clone();
                self.navigate_active(&target);
            }
        }
    }

    fn handle_tabs_tap(&mut self, x: f32, y: f32) {
        let d = self.density;
        let w = self.width;
        let hb = self.header_bottom();

        if y >= self.top_ins && y <= hb {
            if x < 48.0 * d {
                self.return_to_browsing();
            } else if x >= w - 64.0 * d {
                self.close_all_tabs();
            } else if x >= w - 132.0 * d {
                let hp = self.store.settings.homepage.clone();
                self.open_new_tab(hp, false);
            } else if x >= w - 216.0 * d {
                let hp = self.store.settings.homepage.clone();
                self.open_new_tab(hp, true);
            }
            return;
        }

        let pad = 12.0 * d;
        let gap = 10.0 * d;
        let card_w = (w - pad * 2.0 - gap) / 2.0;
        let card_h = card_w * 1.18;
        let local_y = y - hb - pad + self.scroll_y;
        if local_y < 0.0 {
            return;
        }
        let col = if x < pad + card_w + gap * 0.5 { 0 } else { 1 };
        let row = (local_y / (card_h + gap)).floor() as usize;
        let idx = row * 2 + col;
        if idx >= self.tabs.len() {
            return;
        }
        let cx = pad + col as f32 * (card_w + gap);
        let cy = hb + pad + row as f32 * (card_h + gap) - self.scroll_y;
        if x >= cx + card_w - 38.0 * d && y <= cy + 38.0 * d {
            self.close_tab(idx);
        } else {
            self.switch_to_tab(idx);
        }
    }

    fn handle_bookmarks_tap(&mut self, x: f32, y: f32) {
        let d = self.density;
        let w = self.width;
        let hb = self.header_bottom();

        if y >= self.top_ins && y <= hb {
            if x < 48.0 * d {
                self.return_to_browsing();
            } else if x >= w - 76.0 * d {
                let cur_title = self.active().map(|t| t.title.clone()).unwrap_or_default();
                let cur_url = self.active().map(|t| t.url.clone()).unwrap_or_default();
                self.cmds.push(AppCmd::ShowPromptDialog {
                    kind: DIALOG_ADD_BOOKMARK,
                    title: "Add Bookmark".into(),
                    hint1: "Title".into(),
                    val1: cur_title,
                    hint2: "URL".into(),
                    val2: cur_url,
                });
            }
            return;
        }

        let row_h = 62.0 * d;
        let idx = ((y - hb + self.scroll_y) / row_h).floor() as isize;
        if idx < 0 || (idx as usize) >= self.store.bookmarks.len() {
            return;
        }
        let b = self.store.bookmarks[idx as usize].clone();
        if x >= w - 48.0 * d {
            self.store.delete_bookmark(b.id);
            self.cmds.push(AppCmd::SaveStore);
            self.toast("Bookmark deleted");
        } else if x >= w - 92.0 * d {
            self.editing_bookmark_id = Some(b.id);
            self.cmds.push(AppCmd::ShowPromptDialog {
                kind: DIALOG_EDIT_BOOKMARK,
                title: "Edit Bookmark".into(),
                hint1: "Title".into(),
                val1: b.title,
                hint2: "URL".into(),
                val2: b.url,
            });
        } else {
            self.return_to_browsing();
            self.navigate_active(&b.url);
        }
    }

    fn handle_history_tap(&mut self, x: f32, y: f32) {
        let d = self.density;
        let w = self.width;
        let hb = self.header_bottom();

        if y >= self.top_ins && y <= hb {
            if x < 48.0 * d {
                self.return_to_browsing();
            } else if x >= w - 76.0 * d {
                self.store.clear_history();
                self.cmds.push(AppCmd::SaveStore);
                self.toast("History cleared");
            }
            return;
        }

        let row_h = 62.0 * d;
        let idx = ((y - hb + self.scroll_y) / row_h).floor() as isize;
        if idx < 0 || (idx as usize) >= self.store.history.len() {
            return;
        }
        let h = self.store.history[idx as usize].clone();
        if x >= w - 48.0 * d {
            self.store.delete_history(&h.url);
            self.cmds.push(AppCmd::SaveStore);
        } else {
            self.return_to_browsing();
            self.navigate_active(&h.url);
        }
    }

    fn handle_downloads_tap(&mut self, x: f32, y: f32) {
        let d = self.density;
        let w = self.width;
        let hb = self.header_bottom();

        if y >= self.top_ins && y <= hb {
            if x < 48.0 * d {
                self.return_to_browsing();
            } else if x >= w - 96.0 * d {
                self.cmds.push(AppCmd::ShowPromptDialog {
                    kind: DIALOG_ADD_MAGNET,
                    title: "Add Torrent / Magnet".into(),
                    hint1: "magnet:?xt=... or https://...torrent".into(),
                    val1: String::new(),
                    hint2: String::new(),
                    val2: String::new(),
                });
            }
            return;
        }

        // Segmented 2-tab bar: FILES | TORRENTS (42dp)
        let tab_h = 42.0 * d;
        if y > hb && y <= hb + tab_h {
            let new_tab = if x < w * 0.5 { DownloadTab::Files } else { DownloadTab::Torrents };
            if self.download_tab != new_tab {
                self.download_tab = new_tab;
                self.scroll_y = 0.0;
                self.fling_vel = 0.0;
                if new_tab == DownloadTab::Torrents {
                    self.cmds.push(AppCmd::TorrentEnsureStarted);
                }
            }
            return;
        }

        let list_top = hb + tab_h;
        match self.download_tab {
            DownloadTab::Files => {
                let row_h = 68.0 * d;
                let idx = ((y - list_top + self.scroll_y) / row_h).floor() as isize;
                if idx < 0 || (idx as usize) >= self.store.downloads.len() {
                    return;
                }
                let item = self.store.downloads[idx as usize].clone();
                if x >= w - 48.0 * d {
                    self.store.delete_download(item.id);
                    self.cmds.push(AppCmd::SaveStore);
                    self.cmds.push(AppCmd::ForgetManagedDownload(item.id));
                    self.toast("Removed from list");
                } else if item.status == DownloadStatus::Done && !item.path.is_empty() {
                    if is_video_file(&item.path) || is_video_file(&item.mime) {
                        let mut queue = Vec::new();
                        let mut start_idx = 0usize;
                        for dl in &self.store.downloads {
                            if dl.status == DownloadStatus::Done
                                && !dl.path.is_empty()
                                && (is_video_file(&dl.path) || is_video_file(&dl.mime))
                            {
                                if dl.id == item.id {
                                    start_idx = queue.len();
                                }
                                let furl = local_video_url(&dl.path);
                                queue.push(PlaylistVideo {
                                    title: dl.filename.clone(),
                                    source_url: furl,
                                    page_url: dl.url.clone(),
                                });
                            }
                        }
                        self.open_embedded_queue(queue, start_idx, true, false);
                    } else {
                        self.cmds.push(AppCmd::OpenDownload { path: item.path, mime: item.mime });
                    }
                }
            }
            DownloadTab::Torrents => {
                let row_h = 84.0 * d;
                let idx = ((y - list_top + self.scroll_y) / row_h).floor() as isize;
                if idx < 0 || (idx as usize) >= self.torrents.len() {
                    return;
                }
                let t = self.torrents[idx as usize].clone();
                if x >= w - 48.0 * d {
                    self.cmds.push(AppCmd::TorrentRemove { id: t.id, delete_files: false });
                    self.toast("Removed torrent");
                } else if x >= w - 116.0 * d {
                    if t.state == "paused" {
                        self.cmds.push(AppCmd::TorrentResume(t.id));
                        self.toast("Resuming torrent");
                    } else {
                        self.cmds.push(AppCmd::TorrentPause(t.id));
                        self.toast("Paused torrent");
                    }
                } else if t.finished {
                    let vid_queue: Vec<PlaylistVideo> = t
                        .files
                        .iter()
                        .filter(|f| !f.path.is_empty() && (is_video_file(&f.path) || is_video_file(&f.name)))
                        .map(|f| PlaylistVideo {
                            title: if f.name.trim().is_empty() { t.name.clone() } else { f.name.clone() },
                            source_url: format!("dl://{}", f.path),
                            page_url: String::new(),
                        })
                        .collect();
                    if !vid_queue.is_empty() {
                        self.open_embedded_queue(vid_queue, 0, true, false);
                    } else if let Some(first) = t.files.iter().find(|f| !f.path.is_empty()) {
                        self.cmds.push(AppCmd::OpenDownload {
                            path: format!("dl://{}", first.path),
                            mime: "*/*".into(),
                        });
                    } else {
                        self.toast("Saved in Downloads");
                    }
                } else {
                    self.toast("Torrent still downloading");
                }
            }
        }
    }

    fn handle_adblock_tap(&mut self, x: f32, y: f32) {
        let d = self.density;
        let w = self.width;
        let hb = self.header_bottom();

        if y >= self.top_ins && y <= hb {
            if x < 48.0 * d {
                self.return_to_browsing();
            } else if x >= w - 84.0 * d {
                if !self.blocklist_updating {
                    self.blocklist_updating = true;
                    self.cmds.push(AppCmd::UpdateBlockLists);
                    self.toast("Updating filter lists...");
                }
            }
            return;
        }

        let ly = y - hb + self.scroll_y;
        if ly >= 0.0 && ly < 84.0 * d {
            if x >= w - 120.0 * d {
                self.store.settings.adblock_enabled = !self.store.settings.adblock_enabled;
                self.cmds.push(AppCmd::SaveStore);
                self.toast(if self.store.settings.adblock_enabled {
                    "Adblock enabled"
                } else {
                    "Adblock paused"
                });
            }
            return;
        }

        if ly >= 84.0 * d && ly < 132.0 * d {
            if x < w * 0.5 {
                self.enter_element_picker();
            } else {
                self.cmds.push(AppCmd::ShowPromptDialog {
                    kind: DIALOG_ADD_BLOCKLIST,
                    title: "Add Filter List".into(),
                    hint1: "Name (optional)".into(),
                    val1: String::new(),
                    hint2: "https://.../list.txt".into(),
                    val2: String::new(),
                });
            }
            return;
        }

        let mut cur = 132.0 * d;
        cur += 32.0 * d;
        let row_h = 56.0 * d;
        for i in 0..self.store.block_lists.len() {
            if ly >= cur && ly < cur + row_h {
                let id = self.store.block_lists[i].id.clone();
                if x >= w - 48.0 * d {
                    self.store.remove_block_list(&id);
                    self.cmds.push(AppCmd::SaveStore);
                    self.blocklist_updating = true;
                    self.cmds.push(AppCmd::UpdateBlockLists);
                } else {
                    self.store.toggle_block_list(&id);
                    self.cmds.push(AppCmd::SaveStore);
                    self.blocklist_updating = true;
                    self.cmds.push(AppCmd::UpdateBlockLists);
                }
                return;
            }
            cur += row_h;
        }

        let suggested = self.store.suggestions_left();
        if !suggested.is_empty() {
            cur += 32.0 * d;
            for s in suggested {
                if ly >= cur && ly < cur + 52.0 * d {
                    if self.store.add_suggested_list(s) {
                        self.cmds.push(AppCmd::SaveStore);
                        self.blocklist_updating = true;
                        self.cmds.push(AppCmd::UpdateBlockLists);
                        self.toast(format!("Added {}", s.name));
                    }
                    return;
                }
                cur += 52.0 * d;
            }
        }

        if !self.store.element_rules.is_empty() {
            cur += 32.0 * d;
            for i in 0..self.store.element_rules.len() {
                if ly >= cur && ly < cur + 52.0 * d {
                    if x >= w - 54.0 * d {
                        self.store.remove_element_rule(i);
                        self.store.sync_element_rules_to_engine();
                        self.cmds.push(AppCmd::SaveStore);
                        self.toast("Element rule removed");
                    }
                    return;
                }
                cur += 52.0 * d;
            }
        }
    }

    fn handle_settings_tap(&mut self, x: f32, y: f32) {
        let d = self.density;
        let hb = self.header_bottom();

        if y >= self.top_ins && y <= hb {
            if x < 48.0 * d {
                self.return_to_browsing();
            }
            return;
        }

        let row_h = 60.0 * d;
        let idx = ((y - hb + self.scroll_y) / row_h).floor() as isize;
        match idx {
            0 => {
                self.store.settings.search_engine = self.store.settings.search_engine.next();
                self.cmds.push(AppCmd::SaveStore);
            }
            1 => {
                self.cmds.push(AppCmd::ShowPromptDialog {
                    kind: DIALOG_HOMEPAGE,
                    title: "Homepage".into(),
                    hint1: "https://...".into(),
                    val1: self.store.settings.homepage.clone(),
                    hint2: String::new(),
                    val2: String::new(),
                });
            }
            2 => {
                self.store.settings.adblock_enabled = !self.store.settings.adblock_enabled;
                self.cmds.push(AppCmd::SaveStore);
            }
            3 => {
                self.store.settings.block_popups = !self.store.settings.block_popups;
                self.cmds.push(AppCmd::SaveStore);
            }
            4 => {
                self.store.settings.js_enabled = !self.store.settings.js_enabled;
                self.push_web_settings();
            }
            5 => {
                self.store.settings.third_party_cookies = !self.store.settings.third_party_cookies;
                self.push_web_settings();
            }
            6 => {
                self.store.settings.force_dark_pages = !self.store.settings.force_dark_pages;
                self.push_web_settings();
            }
            7 => {
                self.store.settings.desktop_default = !self.store.settings.desktop_default;
                self.cmds.push(AppCmd::SaveStore);
            }
            8 => {
                self.store.settings.do_not_track = !self.store.settings.do_not_track;
                self.push_web_settings();
            }
            9 => {
                self.cmds.push(AppCmd::ClearBrowserData { cache: true, cookies: true });
                self.toast("Cache & cookies cleared");
            }
            10 => {
                self.store.clear_history();
                self.cmds.push(AppCmd::SaveStore);
                self.toast("Browsing history cleared");
            }
            11 => {
                self.cmds.push(AppCmd::CheckForUpdates);
            }
            _ => {}
        }
    }

    fn push_web_settings(&mut self) {
        self.cmds.push(AppCmd::SaveStore);
        self.cmds.push(AppCmd::ApplyWebSettings {
            js: self.store.settings.js_enabled,
            third_party_cookies: self.store.settings.third_party_cookies,
            force_dark: self.store.settings.force_dark_pages,
            do_not_track: self.store.settings.do_not_track,
        });
    }

    fn handle_overlay_tap(&mut self, x: f32, y: f32, now_ms: u64) {
        let d = self.density;
        let w = self.width;
        let h = self.height;

        match self.overlay.clone() {
            Overlay::None => {}
            Overlay::Menu => {
                // Early-Chrome floating top-right scrollable menu (252dp wide)
                let items = self.chrome_menu_items();
                let menu_w = (252.0 * d).min(w - 16.0 * d);
                let menu_x = w - menu_w - 6.0 * d;
                let menu_top = self.top_ins + 4.0 * d;
                let content_h = 52.0 * d + items.len() as f32 * 46.0 * d;
                let max_h = (h - self.top_ins - self.bot_ins - 12.0 * d).max(120.0 * d);
                let menu_h = content_h.min(max_h);
                if x < menu_x || x > menu_x + menu_w || y < menu_top || y > menu_top + menu_h {
                    self.overlay = Overlay::None;
                    self.scroll_y = 0.0;
                    self.sync_webview_layout();
                    return;
                }
                let ly = (y - menu_top) + self.scroll_y;
                if ly < 52.0 * d {
                    // Top 3-button Chrome action bar: [Forward] | [Bookmark Star] | [Reload/Stop]
                    let slot = (((x - menu_x) / menu_w) * 3.0).floor().clamp(0.0, 2.0) as usize;
                    self.overlay = Overlay::None;
                    self.scroll_y = 0.0;
                    if let Some(tab) = self.active().cloned() {
                        match slot {
                            0 => {
                                if tab.can_forward {
                                    self.end_element_picker();
                                    self.cmds.push(AppCmd::GoForward(tab.id));
                                }
                            }
                            1 => {
                                if !tab.url.is_empty() && tab.url != "about:blank" {
                                    let added = self.store.toggle_bookmark(&tab.title, &tab.url, now_ms);
                                    self.cmds.push(AppCmd::SaveStore);
                                    self.toast(if added { "Bookmarked" } else { "Bookmark removed" });
                                }
                            }
                            _ => {
                                if tab.loading {
                                    self.cmds.push(AppCmd::StopLoading(tab.id));
                                } else {
                                    self.end_element_picker();
                                    self.cmds.push(AppCmd::Reload(tab.id));
                                }
                            }
                        }
                    }
                    self.sync_webview_layout();
                    return;
                }
                let row_idx = ((ly - 52.0 * d) / (46.0 * d)).floor() as isize;
                self.scroll_y = 0.0;
                if row_idx >= 0 {
                    if let Some(&action) = items.get(row_idx as usize) {
                        self.exec_chrome_menu_action(action);
                    }
                }
            }
            Overlay::SslInfo => {
                let card_w = (w - 32.0 * d).min(420.0 * d);
                let card_h = 316.0 * d;
                let cx = (w - card_w) * 0.5;
                let cy = (h - card_h) * 0.5;
                if x < cx || x > cx + card_w || y < cy || y > cy + card_h {
                    self.overlay = Overlay::None;
                    self.sync_webview_layout();
                    return;
                }
                if y >= cy + card_h - 48.0 * d {
                    if x < cx + card_w * 0.5 {
                        if let Some(tab) = self.active() {
                            self.cmds.push(AppCmd::CopyText(tab.url.clone()));
                            self.toast("URL copied");
                        }
                    }
                    self.overlay = Overlay::None;
                    self.sync_webview_layout();
                }
            }
            Overlay::LinkContext { url, is_image } => {
                let sheet_h = 286.0 * d;
                let sheet_top = h - self.bot_ins - sheet_h;
                if y < sheet_top {
                    self.overlay = Overlay::None;
                    self.sync_webview_layout();
                    return;
                }
                let row = ((y - sheet_top - 48.0 * d) / (46.0 * d)).floor() as isize;
                let opener_id = self.active().map(|t| t.id);
                self.overlay = Overlay::None;
                match row {
                    0 => self.open_new_tab_with_opener(url, false, opener_id),
                    1 => self.open_new_tab_with_opener(url, true, opener_id),
                    2 => {
                        self.sync_webview_layout();
                        self.cmds.push(AppCmd::CopyText(url));
                        self.toast("Link copied");
                    }
                    3 => {
                        self.sync_webview_layout();
                        let fname = crate::url::filename_from_url(&url);
                        let mime = if is_image { "image/*" } else { "application/octet-stream" };
                        self.on_download_requested(url, fname, mime.into(), now_ms, 0);
                    }
                    4 => {
                        self.sync_webview_layout();
                        self.cmds.push(AppCmd::ShareText(url));
                    }
                    _ => {
                        self.sync_webview_layout();
                    }
                }
            }
            Overlay::VideoFormats { loading, page_url, title, formats, .. } => {
                let rows = formats.len().max(1).min(6);
                let sheet_h = (110.0 + rows as f32 * 52.0) * d;
                let sheet_top = h - self.bot_ins - sheet_h;
                if y < sheet_top {
                    self.overlay = Overlay::None;
                    self.sync_webview_layout();
                    return;
                }
                if loading || formats.is_empty() {
                    return;
                }
                let idx = ((y - sheet_top - 64.0 * d) / (52.0 * d)).floor() as isize;
                if idx >= 0 && (idx as usize) < formats.len() {
                    let f = &formats[idx as usize];
                    let id = self.store.alloc_id();
                    let safe_title = if title.trim().is_empty() { "video".to_string() } else { title.clone() };
                    let fname = format!("{} ({})", safe_title, f.label);
                    self.store.upsert_download(DownloadItem {
                        id,
                        filename: fname.clone(),
                        url: page_url.clone(),
                        path: String::new(),
                        mime: if f.selector.contains("bestaudio") { "audio/*".into() } else { "video/mp4".into() },
                        total_bytes: 0,
                        done_bytes: 0,
                        status: DownloadStatus::Active,
                        started_ms: now_ms,
                        error: None,
                    });
                    self.overlay = Overlay::None;
                    self.download_tab = DownloadTab::Files;
                    self.open_screen(Screen::Downloads);
                    self.cmds.push(AppCmd::SaveStore);
                    self.cmds.push(AppCmd::YtDlpDownload {
                        id,
                        page_url,
                        format_selector: f.selector.clone(),
                        title: safe_title,
                    });
                    self.toast(format!("yt-dlp: downloading {}", f.label));
                }
            }
        }
    }

    pub fn active_tab_has_video(&self) -> bool {
        let Some(tab) = self.active() else {
            return false;
        };
        if self.active_video.as_ref().is_some_and(|v| v.tab_id == tab.id) {
            return true;
        }
        is_known_video_watch_url(&tab.url)
    }

    pub fn chrome_menu_items(&self) -> Vec<ChromeMenuAction> {
        let mut items = Vec::with_capacity(17);
        items.push(ChromeMenuAction::NewTab);
        items.push(ChromeMenuAction::NewPrivateTab);
        let has_video = self.active_tab_has_video();
        if has_video {
            items.push(ChromeMenuAction::WatchInHoloPlayer);
            items.push(ChromeMenuAction::AddToVideoPlaylist);
        }
        if has_video || !self.store.video_playlist.is_empty() {
            items.push(ChromeMenuAction::VideoPlaylist);
        }
        if has_video {
            items.push(ChromeMenuAction::DownloadVideoYtDlp);
        }
        items.push(ChromeMenuAction::Bookmarks);
        items.push(ChromeMenuAction::History);
        items.push(ChromeMenuAction::Downloads);
        items.push(ChromeMenuAction::Torrents);
        items.push(ChromeMenuAction::Adblock);
        items.push(ChromeMenuAction::Share);
        items.push(ChromeMenuAction::FindInPage);
        items.push(ChromeMenuAction::HidePageElement);
        items.push(ChromeMenuAction::DesktopSite);
        items.push(ChromeMenuAction::DarkPages);
        items.push(ChromeMenuAction::Settings);
        items
    }

    fn exec_chrome_menu_action(&mut self, action: ChromeMenuAction) {
        match action {
            ChromeMenuAction::NewTab => {
                let hp = self.store.settings.homepage.clone();
                self.open_new_tab(hp, false);
            }
            ChromeMenuAction::NewPrivateTab => {
                let hp = self.store.settings.homepage.clone();
                self.open_new_tab(hp, true);
            }
            ChromeMenuAction::WatchInHoloPlayer => self.watch_active_in_holo_player(),
            ChromeMenuAction::AddToVideoPlaylist => self.add_active_to_video_playlist(),
            ChromeMenuAction::VideoPlaylist => self.open_saved_video_playlist(),
            ChromeMenuAction::DownloadVideoYtDlp => self.request_ytdlp_for_active(),
            ChromeMenuAction::Bookmarks => self.open_screen(Screen::Bookmarks),
            ChromeMenuAction::History => self.open_screen(Screen::History),
            ChromeMenuAction::Downloads => {
                self.download_tab = DownloadTab::Files;
                self.open_screen(Screen::Downloads);
            }
            ChromeMenuAction::Torrents => {
                self.download_tab = DownloadTab::Torrents;
                self.open_screen(Screen::Downloads);
            }
            ChromeMenuAction::Adblock => self.open_screen(Screen::Adblock),
            ChromeMenuAction::Share => {
                if let Some(tab) = self.active() {
                    let url = tab.url.clone();
                    self.overlay = Overlay::None;
                    self.sync_webview_layout();
                    self.cmds.push(AppCmd::ShareText(url));
                }
            }
            ChromeMenuAction::FindInPage => self.enter_find_in_page(),
            ChromeMenuAction::HidePageElement => self.enter_element_picker(),
            ChromeMenuAction::DesktopSite => {
                self.end_element_picker();
                if let Some(tab) = self.active_mut() {
                    tab.desktop_mode = !tab.desktop_mode;
                    let enabled = tab.desktop_mode;
                    let id = tab.id;
                    self.overlay = Overlay::None;
                    self.cmds.push(AppCmd::SetDesktopMode { tab_id: id, enabled });
                    self.sync_webview_layout();
                    self.toast(if enabled { "Desktop site ON" } else { "Mobile site ON" });
                }
            }
            ChromeMenuAction::DarkPages => {
                self.store.settings.force_dark_pages = !self.store.settings.force_dark_pages;
                let on = self.store.settings.force_dark_pages;
                self.overlay = Overlay::None;
                self.push_web_settings();
                self.sync_webview_layout();
                self.toast(if on { "Dark pages ON" } else { "Dark pages OFF" });
            }
            ChromeMenuAction::Settings => self.open_screen(Screen::Settings),
        }
    }

    pub fn active_display_url(&self) -> String {
        self.active()
            .map(|t| {
                let d = display_url(&t.url);
                if d.is_empty() {
                    "Search or enter address".to_string()
                } else {
                    d
                }
            })
            .unwrap_or_else(|| "Search or enter address".to_string())
    }
}

/// "dl://name" is a file in the Downloads folder; the app fills in where that is
fn local_video_url(path: &str) -> String {
    if path.starts_with("file://") || path.starts_with("dl://") { path.to_string() } else { format!("file://{path}") }
}

fn is_hls_playlist_url(url: &str) -> bool {
    let low = url.trim().to_ascii_lowercase();
    if !(low.starts_with("http://") || low.starts_with("https://")) {
        return false;
    }
    let path = low.split(['?', '#']).next().unwrap_or("");
    path.ends_with(".m3u8")
}

fn is_torrent_url(url: &str) -> bool {
    let low = url.trim().to_ascii_lowercase();
    if !(low.starts_with("http://") || low.starts_with("https://")) {
        return false;
    }
    let path = low.split(['?', '#']).next().unwrap_or("");
    path.ends_with(".torrent")
}

fn is_known_video_watch_url(url: &str) -> bool {
    let low = url.trim().to_ascii_lowercase();
    if !(low.starts_with("http://") || low.starts_with("https://")) {
        return false;
    }
    let no_frag = low.split('#').next().unwrap_or("");
    let path_only = no_frag.split('?').next().unwrap_or("");
    if path_only.ends_with(".mp4")
        || path_only.ends_with(".m3u8")
        || path_only.ends_with(".webm")
        || path_only.ends_with(".mkv")
        || path_only.ends_with(".mov")
    {
        return true;
    }
    let host = extract_host(url).to_ascii_lowercase();
    let after_scheme = no_frag
        .strip_prefix("https://")
        .or_else(|| no_frag.strip_prefix("http://"))
        .unwrap_or("");
    let rest = after_scheme
        .find('/')
        .map(|i| &after_scheme[i..])
        .unwrap_or("");
    if host == "youtu.be" && rest.len() > 1 {
        return true;
    }
    if host.ends_with("youtube.com") || host.ends_with("youtube-nocookie.com") {
        return rest.starts_with("/watch")
            || rest.starts_with("/shorts/")
            || rest.starts_with("/live/")
            || rest.starts_with("/embed/");
    }
    if host.ends_with("vimeo.com") {
        let seg = rest.trim_start_matches('/').split(['/', '?']).next().unwrap_or("");
        return !seg.is_empty() && seg.bytes().all(|b| b.is_ascii_digit());
    }
    if host.ends_with("dailymotion.com") && rest.starts_with("/video/") {
        return true;
    }
    if host.ends_with("bilibili.com") && rest.starts_with("/video/") {
        return true;
    }
    if host.ends_with("nicovideo.jp") && rest.starts_with("/watch/") {
        return true;
    }
    if host.ends_with("tiktok.com") && rest.contains("/video/") {
        return true;
    }
    if host.ends_with("twitch.tv") && rest.starts_with("/videos/") {
        return true;
    }
    if host.ends_with("rumble.com") && rest.starts_with("/v") {
        return true;
    }
    // "example.com" itself and "www.example.com", but not "notexample.com"
    let on = |site: &str| host.strip_suffix(site).is_some_and(|sub| sub.is_empty() || sub.ends_with('.'));
    if on("instagram.com") {
        return ["/reel/", "/reels/", "/p/", "/tv/"].iter().any(|p| rest.starts_with(p));
    }
    if on("facebook.com") {
        return rest.starts_with("/watch") || rest.starts_with("/reel/") || rest.contains("/videos/") || rest.starts_with("/share/");
    }
    if on("fb.watch") || on("v.redd.it") || host == "clips.twitch.tv" {
        return rest.len() > 1;
    }
    if on("reddit.com") {
        return rest.contains("/comments/") || rest.contains("/s/");
    }
    if on("x.com") || on("twitter.com") {
        return rest.contains("/status/");
    }
    if on("twitch.tv") {
        return rest.contains("/clip/");
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabs_navigation_and_back_stack() {
        let mut st = BrowserState::new(BrowserStore::default());
        st.bootstrap_initial_tabs(None);
        assert_eq!(st.tabs.len(), 1);
        assert!(st.webview_should_be_visible());

        st.open_new_tab("https://example.com".into(), true);
        assert_eq!(st.tabs.len(), 2);
        assert!(st.active().unwrap().incognito);

        st.open_screen(Screen::Tabs);
        assert!(!st.webview_should_be_visible());

        st.handle_back();
        assert_eq!(st.screen, Screen::Browsing);
        assert!(st.webview_should_be_visible());

        st.close_tab(1);
        assert_eq!(st.tabs.len(), 1);
        assert!(!st.active().unwrap().incognito);
    }

    #[test]
    fn video_download_is_offered_on_social_posts() {
        for yes in [
            "https://www.instagram.com/reel/Chunk8-jurw/",
            "https://www.facebook.com/cnn/videos/10155529876156509/",
            "https://m.facebook.com/watch/?v=1",
            "https://fb.watch/abc/",
            "https://www.reddit.com/r/videos/comments/6rrwyj/x/",
            "https://x.com/i/web/status/910031516746514432",
            "https://mobile.twitter.com/a/status/1",
            "https://clips.twitch.tv/FaintLightGullWholeWheat",
            "https://www.twitch.tv/xqc/clip/Abc",
        ] {
            assert!(is_known_video_watch_url(yes), "{yes}");
        }
        for no in [
            "https://www.instagram.com/someone/",
            "https://www.reddit.com/r/videos/",
            "https://x.com/home",
            "https://netflix.com/a/status/1",
            "https://fb.watch/",
        ] {
            assert!(!is_known_video_watch_url(no), "{no}");
        }
    }

    #[test]
    fn a_new_page_forgets_the_old_video() {
        let mut st = BrowserState::new(BrowserStore::default());
        st.bootstrap_initial_tabs(Some("https://site.example.com/clip".into()));
        let tid = st.tabs[0].id;
        st.on_sniffed_stream(tid, "https://cdn.example.com/master.m3u8".into());
        assert!(st.active_tab_has_video());
        st.navigate_active("https://other.example.com/");
        assert!(!st.active_tab_has_video());
        st.on_page_started(tid, "https://other.example.com/".into());
        assert!(!st.active_tab_has_video());
    }

    #[test]
    fn a_saved_video_opens_from_the_downloads_folder() {
        assert_eq!(local_video_url("dl://a b.mp4"), "dl://a b.mp4");
        assert_eq!(local_video_url("/x/a.mp4"), "file:///x/a.mp4");
        assert_eq!(local_video_url("file:///x/a.mp4"), "file:///x/a.mp4");
    }

    #[test]
    fn element_picker_commit_saves_rule() {
        let mut st = BrowserState::new(BrowserStore::default());
        st.bootstrap_initial_tabs(Some("https://news.example.com/home".into()));
        st.enter_element_picker();
        assert!(matches!(st.bottom_mode, BottomMode::ElementPicker { .. }));
        st.on_picker_selection("div.banner · 360×80".into());
        st.on_picker_committed("div.banner".into());
        assert_eq!(st.bottom_mode, BottomMode::Nav);
        assert_eq!(st.store.element_rules.len(), 1);
        assert_eq!(st.store.element_rules[0].host, "news.example.com");
    }

    #[test]
    fn loading_a_page_ends_the_element_picker_first() {
        // The picker blocks page loads, so it must be stopped before the user's own load
        let actions: [fn(&mut BrowserState); 3] = [
            |st| st.navigate_active("https://other.example.com"),
            |st| st.exec_chrome_menu_action(ChromeMenuAction::DesktopSite),
            |st| {
                // Reload: third button in the menu's top row
                st.overlay = Overlay::Menu;
                let (x, y) = (st.width - 30.0 * st.density, st.top_ins + 20.0 * st.density);
                tap(st, x, y);
            },
        ];
        for act in actions {
            let mut st = BrowserState::new(BrowserStore::default());
            st.bootstrap_initial_tabs(Some("https://news.example.com/home".into()));
            let id = st.active().unwrap().id;
            st.on_page_progress(id, 100);
            st.enter_element_picker();
            st.cmds.clear();
            act(&mut st);
            assert_eq!(st.bottom_mode, BottomMode::Nav);
            let stop = st.cmds.iter().position(|c| matches!(c, AppCmd::StopElementPicker(_)));
            let load = st.cmds.iter().position(|c| {
                matches!(c, AppCmd::LoadUrl { .. } | AppCmd::Reload(_) | AppCmd::SetDesktopMode { .. })
            });
            assert!(stop.is_some() && load.is_some() && stop < load, "{:?}", st.cmds);
        }
    }

    #[test]
    fn torrent_stats_and_magnet_routing() {
        let mut st = BrowserState::new(BrowserStore::default());
        st.bootstrap_initial_tabs(None);
        st.navigate_active("magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567");
        assert_eq!(st.screen, Screen::Downloads);
        assert_eq!(st.download_tab, DownloadTab::Torrents);
        st.on_torrent_stats_json(
            r#"[{"id":0,"info_hash":"abc","name":"Ubuntu ISO","state":"live","done":500,"total":1000,"down_bps":2048,"up_bps":512,"peers":7,"finished":false}]"#,
        );
        assert_eq!(st.torrents.len(), 1);
        assert_eq!(st.torrents[0].name, "Ubuntu ISO");
        assert_eq!(st.torrents[0].peers, 7);
    }

    #[test]
    fn same_document_navigation_updates_address_and_back_forward_state() {
        let mut st = BrowserState::new(BrowserStore::default());
        st.bootstrap_initial_tabs(Some("https://example.com/".into()));
        let tab_id = st.active().unwrap().id;
        st.on_page_progress(tab_id, 100);

        st.on_history_updated(tab_id, "https://example.com/#details".into(), true, false);
        let tab = st.active().unwrap();
        assert_eq!(tab.url, "https://example.com/#details");
        assert!(tab.can_back);
        assert!(!tab.can_forward);
        assert!(!tab.loading);
        assert_eq!(st.store.saved_tabs[0].url, "https://example.com/#details");

        st.on_history_updated(tab_id, "https://example.com/".into(), false, true);
        let tab = st.active().unwrap();
        assert_eq!(tab.url, "https://example.com/");
        assert!(!tab.can_back);
        assert!(tab.can_forward);
    }

    #[test]
    fn restored_background_tabs_are_lazy_loaded() {
        let mut store = BrowserStore::default();
        store.saved_tabs = vec![
            SavedTab { url: "https://example.com/video.mp4".into(), title: "Video".into(), desktop_mode: false, opener: None },
            SavedTab { url: "https://example.org".into(), title: "Active".into(), desktop_mode: false, opener: None },
        ];
        store.saved_active_tab = 1;
        let mut st = BrowserState::new(store);
        st.bootstrap_initial_tabs(None);
        assert_eq!(st.tabs.len(), 2);
        assert!(!st.tabs[0].loaded);
        assert!(st.tabs[1].loaded);
        let created: Vec<u64> = st.cmds.iter().filter_map(|c| match c {
            AppCmd::CreateWebView { tab_id, .. } => Some(*tab_id),
            _ => None,
        }).collect();
        assert_eq!(created, vec![st.tabs[1].id]);

        st.cmds.clear();
        st.switch_to_tab(0);
        assert!(st.tabs[0].loaded);
        let created2: Vec<u64> = st.cmds.iter().filter_map(|c| match c {
            AppCmd::CreateWebView { tab_id, .. } => Some(*tab_id),
            _ => None,
        }).collect();
        assert_eq!(created2, vec![st.tabs[0].id]);
    }

    #[test]
    fn embedded_player_replay_and_playlist_queue() {
        let mut st = BrowserState::new(BrowserStore::default());
        let q = vec![
            PlaylistVideo { title: "Clip A".into(), source_url: "file:///a.mp4".into(), page_url: "https://a".into() },
            PlaylistVideo { title: "Clip B".into(), source_url: "file:///b.mp4".into(), page_url: "https://b".into() },
        ];
        st.open_embedded_queue(q, 0, true, false);
        assert_eq!(st.screen, Screen::VideoPlayer);
        assert_eq!(st.player.title, "Clip A");

        st.cmds.clear();
        st.on_player_completed();
        assert_eq!(st.player.queue_index, 1);
        assert_eq!(st.player.title, "Clip B");

        st.player.repeat_mode = RepeatMode::One;
        st.cmds.clear();
        st.on_player_completed();
        assert!(matches!(st.cmds.last(), Some(AppCmd::PlayerReplay)));

        st.player.repeat_mode = RepeatMode::All;
        st.cmds.clear();
        st.on_player_completed();
        assert_eq!(st.player.queue_index, 0);
        assert_eq!(st.player.title, "Clip A");

        st.player.queue_index = 1;
        st.player.repeat_mode = RepeatMode::Off;
        st.on_player_completed();
        assert!(st.player.completed);
    }

    #[test]
    fn tabs_screen_scrolls_to_active_tab_position() {
        let mut st = BrowserState::new(BrowserStore::default());
        for i in 0..12 {
            st.open_new_tab(format!("https://example.com/{i}"), false);
        }
        // Active tab is index 11 (row 5) -> opening Tabs must scroll down to focus on it
        st.open_screen(Screen::Tabs);
        assert!(st.max_scroll > 0.0);
        assert!(st.scroll_y > 0.0, "expected scroll_y to focus active tab, got {}", st.scroll_y);

        // Switching to tab 0 (row 0) -> opening Tabs scrolls to top
        st.switch_to_tab(0);
        st.open_screen(Screen::Tabs);
        assert_eq!(st.scroll_y, 0.0);
    }

    #[test]
    fn menu_hides_video_actions_on_non_video_pages() {
        let mut st = BrowserState::new(BrowserStore::default());
        st.bootstrap_initial_tabs(Some("https://en.wikipedia.org/wiki/Rust".into()));
        let items = st.chrome_menu_items();
        assert!(!items.contains(&ChromeMenuAction::WatchInHoloPlayer));
        assert!(!items.contains(&ChromeMenuAction::AddToVideoPlaylist));
        assert!(!items.contains(&ChromeMenuAction::VideoPlaylist));
        assert!(!items.contains(&ChromeMenuAction::DownloadVideoYtDlp));

        // On YouTube watch URL -> shows video actions
        st.navigate_active("https://m.youtube.com/watch?v=jNQXAC9IVRw");
        let yt_items = st.chrome_menu_items();
        assert!(yt_items.contains(&ChromeMenuAction::WatchInHoloPlayer));
        assert!(yt_items.contains(&ChromeMenuAction::AddToVideoPlaylist));
        assert!(yt_items.contains(&ChromeMenuAction::VideoPlaylist));
        assert!(yt_items.contains(&ChromeMenuAction::DownloadVideoYtDlp));

        // Navigating back to a normal page hides video actions again
        st.open_new_tab("https://duckduckgo.com".into(), false);
        let ddg_items = st.chrome_menu_items();
        assert!(!ddg_items.contains(&ChromeMenuAction::WatchInHoloPlayer));

        // Sniffing an HLS stream on any page reveals video actions
        let tid = st.active().unwrap().id;
        st.on_sniffed_stream(tid, "https://cdn.example.com/master.m3u8".into());
        assert!(st.chrome_menu_items().contains(&ChromeMenuAction::WatchInHoloPlayer));
    }

    fn tap(st: &mut BrowserState, x: f32, y: f32) {
        st.on_touch(0, x, y, 0);
        st.on_touch(2, x, y, 0);
    }

    #[test]
    fn toolbar_back_button_goes_back_when_there_is_history() {
        let mut st = BrowserState::new(BrowserStore::default());
        st.show_back_button = true;
        st.bootstrap_initial_tabs(Some("https://example.com/".into()));
        let tab_id = st.active().unwrap().id;
        let (x, y) = (22.0 * st.density, st.top_ins + TOP_BAR_DP * st.density * 0.5);

        // Nothing to go back to yet: button is greyed out and does nothing
        st.cmds.clear();
        assert!(!st.can_go_back());
        tap(&mut st, x, y);
        assert!(st.cmds.is_empty());
        assert_eq!(st.overlay, Overlay::None);

        st.on_history_updated(tab_id, "https://example.com/page".into(), true, false);
        st.cmds.clear();
        assert!(st.can_go_back());
        tap(&mut st, x, y);
        assert!(st.cmds.iter().any(|c| matches!(c, AppCmd::GoBack(id) if *id == tab_id)));

        // The site info icon still works, just moved right of the back button
        let info_x = x + BACK_BTN_DP * st.density;
        tap(&mut st, info_x, y);
        assert_eq!(st.overlay, Overlay::SslInfo);
    }

    #[test]
    fn toolbar_back_button_closes_child_tab() {
        let mut st = BrowserState::new(BrowserStore::default());
        st.show_back_button = true;
        st.bootstrap_initial_tabs(Some("https://origin.example.com".into()));
        let origin_id = st.active().unwrap().id;
        st.open_child_tab(origin_id, "https://child.example.com".into());
        assert!(st.can_go_back());
        let (x, y) = (22.0 * st.density, st.top_ins + TOP_BAR_DP * st.density * 0.5);
        tap(&mut st, x, y);
        assert_eq!(st.tabs.len(), 1);
        assert_eq!(st.active().unwrap().id, origin_id);
        assert!(!st.can_go_back());
    }

    #[test]
    fn back_closes_child_tab_after_app_restart() {
        let mut st = BrowserState::new(BrowserStore::default());
        // A private tab in front shifts positions, since private tabs are never saved
        st.open_new_tab("https://private.example.com".into(), true);
        st.open_new_tab("https://origin.example.com".into(), false);
        let origin_id = st.active().unwrap().id;
        st.open_child_tab(origin_id, "https://child.example.com".into());

        // Save to disk format and start again
        let json = serde_json::to_string(&st.store).unwrap();
        let mut st = BrowserState::new(serde_json::from_str(&json).unwrap());
        st.bootstrap_initial_tabs(None);
        assert_eq!(st.tabs.len(), 2);
        assert_eq!(st.active().unwrap().url, "https://child.example.com");

        assert!(st.can_go_back());
        st.handle_back();
        assert_eq!(st.tabs.len(), 1);
        assert_eq!(st.active().unwrap().url, "https://origin.example.com");
    }

    #[test]
    fn tabs_saved_by_older_versions_still_load() {
        let t: SavedTab =
            serde_json::from_str(r#"{"url":"https://a.com","title":"A","desktop_mode":false}"#).unwrap();
        assert_eq!(t.url, "https://a.com");
    }

    #[test]
    fn toolbar_is_unchanged_without_back_button() {
        let mut st = BrowserState::new(BrowserStore::default());
        st.bootstrap_initial_tabs(Some("https://example.com/".into()));
        let (x, y) = (22.0 * st.density, st.top_ins + TOP_BAR_DP * st.density * 0.5);
        tap(&mut st, x, y);
        assert_eq!(st.overlay, Overlay::SslInfo);
    }

    #[test]
    fn back_on_child_tab_returns_to_origin_tab() {
        let mut st = BrowserState::new(BrowserStore::default());
        st.bootstrap_initial_tabs(Some("https://origin.example.com".into()));
        let origin_id = st.active().unwrap().id;

        st.open_child_tab(origin_id, "https://child.example.com".into());
        assert_eq!(st.tabs.len(), 2);
        assert_eq!(st.active().unwrap().url, "https://child.example.com");
        assert_eq!(st.active().unwrap().opener_tab_id, Some(origin_id));
        st.cmds.clear();

        // Swipe back on child tab with can_back == false closes child and returns to origin
        st.handle_back();
        assert_eq!(st.tabs.len(), 1);
        assert_eq!(st.active().unwrap().id, origin_id);
        assert!(!st.cmds.iter().any(|c| matches!(c, AppCmd::ExitApp)));
        assert!(st.cmds.iter().any(|c| matches!(c, AppCmd::SwitchWebView { tab_id } if *tab_id == origin_id)));
    }

    #[test]
    fn popup_tab_inherits_mode_and_window_close_returns_to_opener() {
        let mut st = BrowserState::new(BrowserStore::default());
        st.bootstrap_initial_tabs(Some("https://claude.ai/login".into()));
        let claude_id = st.active().unwrap().id;
        // Open another unrelated tab in the middle to verify close returns to opener, not just last tab
        st.open_new_tab("https://example.org".into(), false);
        st.switch_to_tab(0);
        assert_eq!(st.active().unwrap().id, claude_id);
        st.cmds.clear();

        st.open_popup_tab(claude_id, 42);
        let popup_id = st.active().unwrap().id;
        assert_eq!(st.tabs.len(), 3);
        assert_eq!(st.active().unwrap().opener_tab_id, Some(claude_id));
        assert!(st.cmds.iter().any(|c| matches!(
            c,
            AppCmd::AttachPopupWebView { tab_id, popup_token: 42, .. } if *tab_id == popup_id
        )));
        st.cmds.clear();

        // Simulate window.close() from OAuth callback
        st.close_tab_by_id(popup_id);
        assert_eq!(st.tabs.len(), 2);
        assert_eq!(st.active().unwrap().id, claude_id);
        assert!(st.cmds.iter().any(|c| matches!(c, AppCmd::CloseWebView { tab_id } if *tab_id == popup_id)));
        assert!(st.cmds.iter().any(|c| matches!(c, AppCmd::SwitchWebView { tab_id } if *tab_id == claude_id)));
    }
}
