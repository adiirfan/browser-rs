//! Holo Browser for iOS: Dark Holo Rust UI (Metal) + Safari WKWebView + adblock-rust.

#[cfg(not(target_os = "ios"))]
fn main() {
    eprintln!("browser-ios is only intended to run on iOS (target_os = \"ios\")");
}

#[cfg(target_os = "ios")]
#[path = "../../app/src/draw_ui.rs"]
mod draw_ui;

#[cfg(target_os = "ios")]
mod ytdlp;

#[cfg(target_os = "ios")]
mod ios_app {
    use super::{draw_ui, ytdlp};

    use std::collections::{HashMap, VecDeque};
    use std::ffi::{CStr, CString};
    use std::os::raw::{c_char, c_int};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Mutex, OnceLock};
    use std::thread;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use browser_core::store::{
        is_list_due, looks_like_filter_list, parse_list_expiry_ms, parse_list_title, BrowserStore,
        DownloadStatus,
    };
    use browser_core::suggestions::parse_opensearch_suggestions;
    use browser_core::ui::{AppCmd, BrowserState, DownloadTab, Screen, SslInfo, VideoState};
    use browser_draw::batch::Batch;
    use browser_platform::render::{Renderer, RendererConfig};
    use browser_platform::GpuCtx;
    use jellytorrent::service::{Event as TorrentEvent, Service as TorrentService};

    use draw_ui::THUMB_PX;

    static ADBLOCK_ON: AtomicBool = AtomicBool::new(true);
    static POPUPS_ON: AtomicBool = AtomicBool::new(true);

    unsafe extern "C" {
        fn hb_ios_main(argc: c_int, argv: *mut *mut c_char) -> c_int;
        fn hb_host_request_redraw();
        fn hb_host_sync_webview_layout(visible: bool, interactive: bool, top_px: i32, bottom_px: i32);
        fn hb_host_create_webview(tab_id: u64, incognito: bool, desktop: bool, url: *const c_char);
        fn hb_host_attach_popup_webview(tab_id: u64, popup_token: u64, incognito: bool, desktop: bool);
        fn hb_host_switch_webview(tab_id: u64);
        fn hb_host_close_webview(tab_id: u64);
        fn hb_host_load_url(tab_id: u64, url: *const c_char);
        fn hb_host_go_back(tab_id: u64);
        fn hb_host_go_forward(tab_id: u64);
        fn hb_host_reload(tab_id: u64);
        fn hb_host_stop_loading(tab_id: u64);
        fn hb_host_set_desktop_mode(tab_id: u64, enabled: bool);
        fn hb_host_apply_web_settings(
            js: bool,
            third_party_cookies: bool,
            force_dark: bool,
            do_not_track: bool,
            adblock_enabled: bool,
        );
        fn hb_host_capture_tab_thumb(tab_id: u64);
        fn hb_host_show_url_input(
            show: bool,
            initial_text: *const c_char,
            select_all: bool,
            top_px: i32,
            height_px: i32,
            left_px: i32,
            right_px: i32,
        );
        fn hb_host_show_find_input(
            show: bool,
            initial_text: *const c_char,
            top_px: i32,
            height_px: i32,
            left_px: i32,
            right_px: i32,
        );
        fn hb_host_find_in_page(tab_id: u64, query: *const c_char);
        fn hb_host_find_next(tab_id: u64, forward: bool);
        fn hb_host_clear_find(tab_id: u64);
        fn hb_host_start_picker(tab_id: u64);
        fn hb_host_picker_bigger(tab_id: u64);
        fn hb_host_picker_smaller(tab_id: u64);
        fn hb_host_picker_commit(tab_id: u64);
        fn hb_host_stop_picker(tab_id: u64);
        fn hb_host_inject_hide_css(tab_id: u64, css: *const c_char);
        fn hb_host_fetch_suggestions(query: *const c_char, engine_url: *const c_char);
        fn hb_host_fetch_url_sync(url: *const c_char, out_data: *mut *mut u8, out_len: *mut usize) -> bool;
        fn hb_host_free_bytes(ptr: *mut u8);
        fn hb_host_install_content_blockers(jsons: *const *const c_char, count: usize, enabled: bool);
        fn hb_host_start_download(
            id: u64,
            url: *const c_char,
            filename: *const c_char,
            mime: *const c_char,
            blob_token: u64,
        );
        fn hb_host_open_download(path: *const c_char, mime: *const c_char);
        fn hb_host_share_text(text: *const c_char);
        fn hb_host_copy_text(text: *const c_char);
        fn hb_host_clear_data(cache: bool, cookies: bool);
        fn hb_host_show_prompt_dialog(
            kind: i32,
            title: *const c_char,
            hint1: *const c_char,
            val1: *const c_char,
            hint2: *const c_char,
            val2: *const c_char,
        );
        fn hb_host_video_cmd(tab_id: u64, cmd_json: *const c_char);
        fn hb_host_player_open(
            source_url: *const c_char,
            page_url: *const c_char,
            title: *const c_char,
            start_ms: i64,
        );
        fn hb_host_player_close();
        fn hb_host_player_toggle_play();
        fn hb_host_player_replay();
        fn hb_host_player_seek_to(pos_ms: i64);
        fn hb_host_player_set_speed(speed: f32);
        fn hb_host_player_set_brightness(v: f32);
        fn hb_host_player_set_volume(v: f32);
        fn hb_host_player_toggle_rotate();
        fn hb_host_exit_web_fullscreen(tab_id: u64);
        fn hb_host_downloads_dir() -> *const c_char;
        fn hb_host_set_keep_awake(on: bool);
        fn hb_host_background_done();
    }

    struct StderrLogger;
    impl log::Log for StderrLogger {
        fn enabled(&self, md: &log::Metadata) -> bool {
            md.level() <= log::Level::Info
        }
        fn log(&self, rec: &log::Record) {
            if self.enabled(rec.metadata()) {
                eprintln!("[HoloBrowser {}] {}", rec.level(), rec.args());
            }
        }
        fn flush(&self) {}
    }
    static LOGGER: StderrLogger = StderrLogger;

    enum BgEvent {
        BlockListsUpdated {
            results: Vec<(String, Option<String>, Option<u64>, Option<String>)>,
            cb_jsons: Vec<String>,
            compiled: bool,
        },
        TorrentStats { json: String, downloading: bool },
        Video(ytdlp::Event),
        Toast(String),
    }

    struct IosRuntime {
        data_dir: PathBuf,
        gpu: GpuCtx,
        renderer: Renderer,
        batch: Batch,
        state: BrowserState,
        pending_thumbs: HashMap<String, Vec<u8>>,
        /// Video links a tab's page has loaded, with the page they were seen on
        sniffed_streams: HashMap<u64, (String, Vec<String>)>,
        dirty: bool,
    }

    static RUNTIME: OnceLock<Mutex<Option<IosRuntime>>> = OnceLock::new();
    static TORRENTS: OnceLock<TorrentService> = OnceLock::new();
    static DOWNLOADS_DIR: OnceLock<PathBuf> = OnceLock::new();
    /// How long torrents keep going off the screen: iOS allows about 30 s in all, and stopping takes a few.
    const TORRENT_GRACE: Duration = Duration::from_secs(15);

    /// iOS gives an app some time after it leaves the screen; it ends when nothing needs it any more
    static IN_BACKGROUND: AtomicBool = AtomicBool::new(false);
    static TORRENTS_QUIET: AtomicBool = AtomicBool::new(false);
    /// A locked phone stops downloads, so it stays awake while someone is watching one
    static AWAKE_TORRENT: AtomicBool = AtomicBool::new(false);
    static AWAKE_VIDEO: AtomicBool = AtomicBool::new(false);

    static BG_EVENTS: OnceLock<Mutex<VecDeque<BgEvent>>> = OnceLock::new();

    fn runtime_slot() -> &'static Mutex<Option<IosRuntime>> {
        RUNTIME.get_or_init(|| Mutex::new(None))
    }

    fn bg_events() -> &'static Mutex<VecDeque<BgEvent>> {
        BG_EVENTS.get_or_init(|| Mutex::new(VecDeque::new()))
    }

    fn now_ms() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0)
    }

    fn cstr_to_string(ptr: *const c_char) -> String {
        if ptr.is_null() {
            return String::new();
        }
        unsafe { CStr::from_ptr(ptr) }.to_string_lossy().into_owned()
    }

    fn to_cstring(s: &str) -> CString {
        CString::new(s.replace('\0', "")).unwrap_or_else(|_| CString::new("").unwrap())
    }

    fn install_cb_jsons(jsons: &[String], enabled: bool) {
        let cstrs: Vec<CString> = jsons.iter().map(|s| to_cstring(s)).collect();
        let ptrs: Vec<*const c_char> = cstrs.iter().map(|c| c.as_ptr()).collect();
        unsafe {
            hb_host_install_content_blockers(ptrs.as_ptr(), ptrs.len(), enabled);
        }
    }

    fn load_cb_jsons_from_dir(dir: &Path) -> Vec<String> {
        let mut out = Vec::new();
        for idx in 0..16 {
            let p = dir.join(format!("adblock_cb_{idx}.json"));
            match std::fs::read_to_string(&p) {
                Ok(s) if !s.trim().is_empty() => out.push(s),
                _ => break,
            }
        }
        out
    }

    fn save_cb_jsons_to_dir(dir: &Path, jsons: &[String]) {
        for idx in 0..16 {
            let p = dir.join(format!("adblock_cb_{idx}.json"));
            if idx < jsons.len() {
                let _ = std::fs::write(&p, &jsons[idx]);
            } else {
                let _ = std::fs::remove_file(&p);
            }
        }
    }

    fn fetch_url_via_host(url: &str) -> Option<String> {
        let cu = to_cstring(url);
        let mut ptr: *mut u8 = std::ptr::null_mut();
        let mut len: usize = 0;
        let ok = unsafe { hb_host_fetch_url_sync(cu.as_ptr(), &mut ptr, &mut len) };
        if !ok || ptr.is_null() || len == 0 {
            if !ptr.is_null() {
                unsafe { hb_host_free_bytes(ptr) };
            }
            return None;
        }
        let slice = unsafe { std::slice::from_raw_parts(ptr, len) };
        let text = String::from_utf8_lossy(slice).into_owned();
        unsafe { hb_host_free_bytes(ptr) };
        Some(text)
    }

    fn spawn_blocklist_update(data_dir: PathBuf, lists: Vec<(String, String, bool)>) {
        thread::spawn(move || {
            let lists_dir = data_dir.join("lists");
            let _ = std::fs::create_dir_all(&lists_dir);

            let mut results = Vec::new();
            let mut texts: Vec<String> = Vec::new();

            for (id, url, enabled) in lists {
                if !enabled {
                    continue;
                }
                let cache_path = lists_dir.join(format!("{id}.txt"));
                let fetched = fetch_url_via_host(&url);
                match fetched {
                    Some(body) if looks_like_filter_list(&body) => {
                        let title = parse_list_title(&body);
                        let exp = parse_list_expiry_ms(&body);
                        let _ = std::fs::write(&cache_path, &body);
                        texts.push(body);
                        results.push((id, title, Some(exp), None));
                    }
                    Some(_) => {
                        if let Ok(cached) = std::fs::read_to_string(&cache_path) {
                            texts.push(cached);
                        }
                        results.push((id, None, None, Some("Invalid filter list".into())));
                    }
                    None => {
                        if let Ok(cached) = std::fs::read_to_string(&cache_path) {
                            texts.push(cached);
                        }
                        results.push((id, None, None, Some("Download failed".into())));
                    }
                }
            }

            let mut compiled = false;
            let mut cb_jsons = Vec::new();
            if !texts.is_empty() {
                let refs: Vec<&str> = texts.iter().map(|s| s.as_str()).collect();
                let engine_bytes = jellyblock::compile(&refs);
                if jellyblock::BLOCKER.load(&engine_bytes) {
                    let _ = std::fs::write(data_dir.join("adblock_engine.dat"), &engine_bytes);
                    compiled = true;
                }
                cb_jsons = jellyblock::compile_content_blocking(&refs);
                if !cb_jsons.is_empty() {
                    save_cb_jsons_to_dir(&data_dir, &cb_jsons);
                    compiled = true;
                }
                log::info!(
                    "adblock: compiled {} lists -> engine {} bytes, {} WKContentRuleList chunk(s)",
                    refs.len(),
                    engine_bytes.len(),
                    cb_jsons.len()
                );
            }

            bg_events().lock().unwrap().push_back(BgEvent::BlockListsUpdated {
                results,
                cb_jsons,
                compiled,
            });
            unsafe { hb_host_request_redraw() };
        });
    }

    fn push_bg_event(ev: BgEvent) {
        bg_events().lock().unwrap().push_back(ev);
        unsafe { hb_host_request_redraw() };
    }

    fn start_torrent_service(data_dir: &Path) {
        let downloads = PathBuf::from(cstr_to_string(unsafe { hb_host_downloads_dir() }));
        let _ = DOWNLOADS_DIR.set(downloads.clone());
        let cfg = jellytorrent::Config::new(downloads, data_dir.join("torrent_state"));
        let _ = TORRENTS.set(TorrentService::new(cfg, TORRENT_GRACE, |ev| match ev {
            TorrentEvent::Stats { json, downloading } => push_bg_event(BgEvent::TorrentStats { json, downloading }),
            TorrentEvent::Message(m) => push_bg_event(BgEvent::Toast(m)),
            TorrentEvent::Suspended => {
                TORRENTS_QUIET.store(true, Ordering::Relaxed);
                end_background_time();
            }
        }));
    }

    fn end_background_time() {
        if IN_BACKGROUND.load(Ordering::Relaxed)
            && TORRENTS_QUIET.load(Ordering::Relaxed)
            && !ytdlp::is_downloading()
        {
            unsafe { hb_host_background_done() };
        }
    }

    fn on_video_event(ev: ytdlp::Event) {
        if matches!(ev, ytdlp::Event::Ended) {
            end_background_time();
        }
        push_bg_event(BgEvent::Video(ev));
    }

    fn keep_awake(flag: &AtomicBool, on: bool) {
        flag.store(on, Ordering::Relaxed);
        let any = AWAKE_TORRENT.load(Ordering::Relaxed) || AWAKE_VIDEO.load(Ordering::Relaxed);
        unsafe { hb_host_set_keep_awake(any) };
    }

    /// "dl://name" is a file in the Downloads folder, whose full path changes when iOS updates the app.
    fn local_path(path: &str) -> String {
        match (path.strip_prefix("dl://"), DOWNLOADS_DIR.get()) {
            (Some(rel), Some(dir)) => dir.join(rel).to_string_lossy().into_owned(),
            // Names may hold spaces, "#" or "%", which only work as a plain path
            _ => path.strip_prefix("file://").unwrap_or(path).to_string(),
        }
    }

    fn flush_cmds() {
        for _ in 0..8 {
            let (cmds, data_dir, adblock_on, block_lists, links, active_url) = {
                let mut guard = runtime_slot().lock().unwrap();
                let Some(rt) = guard.as_mut() else {
                    return;
                };
                ADBLOCK_ON.store(rt.state.store.settings.adblock_enabled, Ordering::Relaxed);
                POPUPS_ON.store(rt.state.store.settings.block_popups, Ordering::Relaxed);
                if rt.state.cmds.is_empty() {
                    return;
                }
                let cmds: Vec<AppCmd> = rt.state.cmds.drain(..).collect();
                let dd = rt.data_dir.clone();
                let ab = rt.state.store.settings.adblock_enabled;
                let lists: Vec<(String, String, bool)> = rt
                    .state
                    .store
                    .block_lists
                    .iter()
                    .map(|l| (l.id.clone(), l.url.clone(), l.enabled))
                    .collect();
                let (tab_id, url) = rt.state.active().map(|t| (t.id, t.url.clone())).unwrap_or_default();
                // Only links that belong to the page being shown now
                let playing = rt.state.active_video.as_ref().filter(|v| v.page_url == url && v.src_url.starts_with("http"));
                let mut links: Vec<String> = playing.map(|v| v.src_url.clone()).into_iter().collect();
                if let Some((_, seen)) = rt.sniffed_streams.get(&tab_id).filter(|(page, _)| *page == url) {
                    links.extend(seen.iter().filter(|l| !links.contains(l)).cloned().collect::<Vec<_>>());
                }
                (cmds, dd, ab, lists, links, url)
            };

            for cmd in cmds {
                dispatch_cmd_unlocked(
                    cmd,
                    &data_dir,
                    adblock_on,
                    &block_lists,
                    &links,
                    &active_url,
                );
            }
        }
    }

    fn dispatch_cmd_unlocked(
        cmd: AppCmd,
        data_dir: &Path,
        adblock_on: bool,
        block_lists: &[(String, String, bool)],
        links: &[String],
        active_url: &str,
    ) {
        // A video link seen on the open page says nothing about other pages
        let links_for = |page: &str| if page == active_url { links } else { &[] };
        match cmd {
            AppCmd::SyncWebViewLayout { visible, interactive, top_px, bottom_px } => unsafe {
                hb_host_sync_webview_layout(visible, interactive, top_px, bottom_px);
            },
            AppCmd::CreateWebView { tab_id, incognito, desktop, url } => {
                let cu = to_cstring(&url);
                unsafe { hb_host_create_webview(tab_id, incognito, desktop, cu.as_ptr()) };
            }
            AppCmd::AttachPopupWebView { tab_id, popup_token, incognito, desktop } => unsafe {
                hb_host_attach_popup_webview(tab_id, popup_token, incognito, desktop);
            },
            AppCmd::SwitchWebView { tab_id } => unsafe { hb_host_switch_webview(tab_id) },
            AppCmd::CloseWebView { tab_id } => unsafe { hb_host_close_webview(tab_id) },
            AppCmd::LoadUrl { tab_id, url } => {
                let cu = to_cstring(&url);
                unsafe { hb_host_load_url(tab_id, cu.as_ptr()) };
            }
            AppCmd::GoBack(tab_id) => unsafe { hb_host_go_back(tab_id) },
            AppCmd::GoForward(tab_id) => unsafe { hb_host_go_forward(tab_id) },
            AppCmd::Reload(tab_id) => unsafe { hb_host_reload(tab_id) },
            AppCmd::StopLoading(tab_id) => unsafe { hb_host_stop_loading(tab_id) },
            AppCmd::SetDesktopMode { tab_id, enabled } => unsafe {
                hb_host_set_desktop_mode(tab_id, enabled);
            },
            AppCmd::ApplyWebSettings { js, third_party_cookies, force_dark, do_not_track } => unsafe {
                hb_host_apply_web_settings(js, third_party_cookies, force_dark, do_not_track, adblock_on);
            },
            AppCmd::CaptureTabThumb(tab_id) => unsafe { hb_host_capture_tab_thumb(tab_id) },
            AppCmd::ShowUrlInput { show, initial_text, select_all, top_px, height_px, left_px, right_px } => {
                let ct = to_cstring(&initial_text);
                unsafe {
                    hb_host_show_url_input(show, ct.as_ptr(), select_all, top_px, height_px, left_px, right_px);
                }
            }
            AppCmd::ShowFindInput { show, initial_text, top_px, height_px, left_px, right_px } => {
                let ct = to_cstring(&initial_text);
                unsafe {
                    hb_host_show_find_input(show, ct.as_ptr(), top_px, height_px, left_px, right_px);
                }
            }
            AppCmd::FindInPage { tab_id, query } => {
                let cq = to_cstring(&query);
                unsafe { hb_host_find_in_page(tab_id, cq.as_ptr()) };
            }
            AppCmd::FindNext { tab_id, forward } => unsafe { hb_host_find_next(tab_id, forward) },
            AppCmd::ClearFind(tab_id) => unsafe { hb_host_clear_find(tab_id) },
            AppCmd::StartElementPicker(tab_id) => unsafe { hb_host_start_picker(tab_id) },
            AppCmd::PickerBigger(tab_id) => unsafe { hb_host_picker_bigger(tab_id) },
            AppCmd::PickerSmaller(tab_id) => unsafe { hb_host_picker_smaller(tab_id) },
            AppCmd::PickerCommit(tab_id) => unsafe { hb_host_picker_commit(tab_id) },
            AppCmd::StopElementPicker(tab_id) => unsafe { hb_host_stop_picker(tab_id) },
            AppCmd::InjectHideCss { tab_id, css } => {
                let cc = to_cstring(&css);
                unsafe { hb_host_inject_hide_css(tab_id, cc.as_ptr()) };
            }
            AppCmd::FetchSuggestions { query, engine_url } => {
                let cq = to_cstring(&query);
                let ce = to_cstring(&engine_url);
                unsafe { hb_host_fetch_suggestions(cq.as_ptr(), ce.as_ptr()) };
            }
            AppCmd::UpdateBlockLists => {
                spawn_blocklist_update(data_dir.to_path_buf(), block_lists.to_vec());
            }
            AppCmd::StartDownload { id, url, filename, mime, blob_token } => {
                let cu = to_cstring(&url);
                let cf = to_cstring(&filename);
                let cm = to_cstring(&mime);
                unsafe { hb_host_start_download(id, cu.as_ptr(), cf.as_ptr(), cm.as_ptr(), blob_token) };
            }
            AppCmd::OpenDownload { path, mime } => {
                let cp = to_cstring(&local_path(&path));
                let cm = to_cstring(&mime);
                unsafe { hb_host_open_download(cp.as_ptr(), cm.as_ptr()) };
            }
            AppCmd::ForgetManagedDownload(id) => ytdlp::cancel(id),
            AppCmd::ShareText(text) => {
                let ct = to_cstring(&text);
                unsafe { hb_host_share_text(ct.as_ptr()) };
            }
            AppCmd::CopyText(text) => {
                let ct = to_cstring(&text);
                unsafe { hb_host_copy_text(ct.as_ptr()) };
            }
            AppCmd::ClearBrowserData { cache, cookies } => unsafe {
                hb_host_clear_data(cache, cookies);
            },
            AppCmd::CheckForUpdates => {
                let mut guard = runtime_slot().lock().unwrap();
                if let Some(rt) = guard.as_mut() {
                    rt.state.update_status = "Holo Browser iOS v2.2.0 (WebKit)".into();
                    rt.state.toast("Holo Browser iOS v2.2.0");
                    rt.dirty = true;
                }
            }
            AppCmd::ShowPromptDialog { kind, title, hint1, val1, hint2, val2 } => {
                let ct = to_cstring(&title);
                let ch1 = to_cstring(&hint1);
                let cv1 = to_cstring(&val1);
                let ch2 = to_cstring(&hint2);
                let cv2 = to_cstring(&val2);
                unsafe {
                    hb_host_show_prompt_dialog(
                        kind,
                        ct.as_ptr(),
                        ch1.as_ptr(),
                        cv1.as_ptr(),
                        ch2.as_ptr(),
                        cv2.as_ptr(),
                    );
                }
            }
            AppCmd::TorrentEnsureStarted => with_torrents(|t| t.start()),
            AppCmd::TorrentAddMagnet(source) | AppCmd::TorrentAddUrl(source) => with_torrents(|t| t.add(source)),
            AppCmd::TorrentPause(id) => with_torrents(|t| t.pause(id)),
            AppCmd::TorrentResume(id) => with_torrents(|t| t.resume(id)),
            AppCmd::TorrentRemove { id, delete_files } => with_torrents(|t| t.remove(id, delete_files)),
            AppCmd::YtDlpFetchFormats(page_url) => ytdlp::formats(&page_url, "", links_for(&page_url)),
            AppCmd::YtDlpResolveStream { page_url, title } => {
                if let Some(src) = links_for(&page_url).first() {
                    let mut guard = runtime_slot().lock().unwrap();
                    if let Some(rt) = guard.as_mut() {
                        rt.state.on_ytdlp_stream_resolved(page_url, title, src.to_string(), String::new());
                        rt.dirty = true;
                    }
                } else {
                    ytdlp::stream(&page_url, &title, &[]);
                }
            }
            AppCmd::YtDlpDownload { id, page_url, format_selector, title } => {
                if let Some(dir) = DOWNLOADS_DIR.get() {
                    ytdlp::download(id, &page_url, &format_selector, &title, dir, links_for(&page_url));
                }
            }
            AppCmd::VideoCmd { tab_id, cmd_json } => {
                let cj = to_cstring(&cmd_json);
                unsafe { hb_host_video_cmd(tab_id, cj.as_ptr()) };
            }
            AppCmd::PlayerOpen { source_url, page_url, title, start_ms } => {
                let cs = to_cstring(&local_path(&source_url));
                let cp = to_cstring(&page_url);
                let ct = to_cstring(&title);
                unsafe { hb_host_player_open(cs.as_ptr(), cp.as_ptr(), ct.as_ptr(), start_ms) };
            }
            AppCmd::PlayerClose => unsafe { hb_host_player_close() },
            AppCmd::PlayerTogglePlay => unsafe { hb_host_player_toggle_play() },
            AppCmd::PlayerReplay => unsafe { hb_host_player_replay() },
            AppCmd::PlayerSeekTo(ms) => unsafe { hb_host_player_seek_to(ms) },
            AppCmd::PlayerSetSpeed(s) => unsafe { hb_host_player_set_speed(s) },
            AppCmd::PlayerSetBrightness(v) => unsafe { hb_host_player_set_brightness(v) },
            AppCmd::PlayerSetVolume(v) => unsafe { hb_host_player_set_volume(v) },
            AppCmd::PlayerToggleRotate => unsafe { hb_host_player_toggle_rotate() },
            AppCmd::ExitWebFullscreen(tab_id) => unsafe { hb_host_exit_web_fullscreen(tab_id) },
            AppCmd::SaveStore => {
                let guard = runtime_slot().lock().unwrap();
                if let Some(rt) = guard.as_ref() {
                    rt.state.store.save(&rt.data_dir);
                }
            }
            AppCmd::ExitApp => {}
        }
    }

    fn with_torrents(f: impl FnOnce(&TorrentService)) {
        if let Some(t) = TORRENTS.get() {
            f(t);
        }
    }

    fn with_rt(f: impl FnOnce(&mut IosRuntime)) {
        {
            let mut guard = runtime_slot().lock().unwrap();
            if let Some(rt) = guard.as_mut() {
                f(rt);
                rt.dirty = true;
            } else {
                return;
            }
        }
        flush_cmds();
    }

    pub fn entry() {
        let _ = log::set_logger(&LOGGER);
        log::set_max_level(log::LevelFilter::Info);
        unsafe {
            hb_ios_main(0, std::ptr::null_mut());
        }
    }

    // ---- Exported C callbacks (ObjC -> Rust) ----

    #[unsafe(no_mangle)]
    pub extern "C" fn hb_rs_init(
        data_dir: *const c_char,
        fonts_dir: *const c_char,
        bundle_dir: *const c_char,
        density: f32,
        width: f32,
        height: f32,
        top_ins: f32,
        bot_ins: f32,
    ) {
        let dd = PathBuf::from(cstr_to_string(data_dir));
        let fd = cstr_to_string(fonts_dir);
        let bd = PathBuf::from(cstr_to_string(bundle_dir));
        browser_platform::fonts::set_font_dir(fd);

        let store = BrowserStore::load(&dd);
        ADBLOCK_ON.store(store.settings.adblock_enabled, Ordering::Relaxed);
        POPUPS_ON.store(store.settings.block_popups, Ordering::Relaxed);
        store.sync_element_rules_to_engine();

        // Load cached or pre-bundled adblock engine + WKContentRuleList JSONs
        let mut loaded_engine = false;
        for cand in [dd.join("adblock_engine.dat"), bd.join("adblock_engine.dat")] {
            if let Ok(bytes) = std::fs::read(&cand) {
                if jellyblock::BLOCKER.load(&bytes) {
                    loaded_engine = true;
                    log::info!("adblock: loaded engine from {:?} ({} bytes)", cand, bytes.len());
                    break;
                }
            }
        }
        let mut cb_jsons = load_cb_jsons_from_dir(&dd);
        if cb_jsons.is_empty() {
            cb_jsons = load_cb_jsons_from_dir(&bd);
        }
        if !cb_jsons.is_empty() {
            log::info!("adblock: installing {} precompiled WKContentRuleList chunk(s)", cb_jsons.len());
            install_cb_jsons(&cb_jsons, store.settings.adblock_enabled);
        }

        let gpu = GpuCtx::new();
        let cfg = RendererConfig {
            image_atlas: (1024, 512),
            image_atlas_max_h: 2048,
            glyph_atlas: (1024, 1024),
        };
        let mut renderer = Renderer::new(&gpu, cfg);
        renderer.load_fonts();

        let mut state = BrowserState::new(store);
        state.density = density.max(1.0);
        state.width = width.max(1.0);
        state.height = height.max(1.0);
        state.top_ins = top_ins.max(0.0);
        state.bot_ins = bot_ins.max(0.0);
        state.show_back_button = true;
        state.blocklist_ready = loaded_engine || !cb_jsons.is_empty();
        state.bootstrap_initial_tabs(None);
        state.sync_webview_layout();

        let now = now_ms();
        let needs_update = state.store.settings.adblock_enabled
            && (!state.blocklist_ready || state.store.block_lists.iter().any(|l| is_list_due(l, now)));
        if needs_update {
            state.blocklist_updating = true;
            state.cmds.push(AppCmd::UpdateBlockLists);
        }

        let init_js = state.store.settings.js_enabled;
        let init_3p = state.store.settings.third_party_cookies;
        let init_dark = state.store.settings.force_dark_pages;
        let init_dnt = state.store.settings.do_not_track;
        let init_ab = state.store.settings.adblock_enabled;

        start_torrent_service(&dd);
        ytdlp::init(&bd, dd.join("ytdlp"), on_video_event);
        let rt = IosRuntime {
            data_dir: dd,
            gpu,
            renderer,
            batch: Batch::new(),
            state,
            pending_thumbs: HashMap::new(),
            sniffed_streams: HashMap::new(),
            dirty: true,
        };
        *runtime_slot().lock().unwrap() = Some(rt);
        unsafe {
            hb_host_apply_web_settings(init_js, init_3p, init_dark, init_dnt, init_ab);
        }
        flush_cmds();
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hb_rs_resize(width: f32, height: f32, density: f32, top_ins: f32, bot_ins: f32) {
        with_rt(|rt| {
            rt.state.width = width.max(1.0);
            rt.state.height = height.max(1.0);
            rt.state.density = density.max(1.0);
            rt.state.top_ins = top_ins.max(0.0);
            rt.state.bot_ins = bot_ins.max(0.0);
            rt.state.sync_webview_layout();
        });
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hb_rs_poll_async() {
        let events: Vec<BgEvent> = bg_events().lock().unwrap().drain(..).collect();
        if events.is_empty() {
            return;
        }
        with_rt(|rt| {
            let now = now_ms();
            for ev in events {
                match ev {
                    BgEvent::BlockListsUpdated { results, cb_jsons, compiled } => {
                        for (id, title, expiry, err) in results {
                            if let Some(l) = rt.state.store.block_lists.iter_mut().find(|l| l.id == id) {
                                if let Some(t) = title {
                                    l.name = t;
                                }
                                if let Some(exp) = expiry {
                                    l.expires_ms = exp;
                                }
                                l.error = err.clone();
                                if err.is_none() {
                                    l.updated_ms = now;
                                }
                            }
                        }
                        rt.state.blocklist_updating = false;
                        if !cb_jsons.is_empty() {
                            install_cb_jsons(&cb_jsons, rt.state.store.settings.adblock_enabled);
                        }
                        if compiled {
                            rt.state.blocklist_ready = true;
                            rt.state.toast("Adblock filters updated");
                        }
                        rt.state.store.save(&rt.data_dir);
                    }
                    BgEvent::TorrentStats { json, downloading } => {
                        rt.state.on_torrent_stats_json(&json);
                        let watching = rt.state.screen == Screen::Downloads
                            && rt.state.download_tab == DownloadTab::Torrents;
                        keep_awake(&AWAKE_TORRENT, downloading && watching);
                    }
                    BgEvent::Video(ev) => apply_video_event(rt, ev),
                    BgEvent::Toast(m) => rt.state.toast(m),
                }
            }
        });
    }

    fn apply_video_event(rt: &mut IosRuntime, ev: ytdlp::Event) {
        use ytdlp::Event;
        match ev {
            Event::Formats { page, title, formats, error } => rt.state.on_video_formats(page, title, formats, error),
            Event::Stream { page, title, url, error } => rt.state.on_ytdlp_stream_resolved(page, title, url, error),
            Event::Progress { id, done, total } => {
                rt.state.on_download_progress(id, done, total, String::new(), DownloadStatus::Active, None);
            }
            Event::Done { id, size, path } => {
                rt.state.on_download_progress(id, size, size, path, DownloadStatus::Done, None);
            }
            Event::Failed { id, error } => {
                rt.state.on_download_progress(id, 0, 0, String::new(), DownloadStatus::Failed, Some(error));
            }
            Event::Toast(m) => rt.state.toast(m),
            Event::Ended => {}
        }
        let watching = rt.state.screen == Screen::Downloads && rt.state.download_tab == DownloadTab::Files;
        keep_awake(&AWAKE_VIDEO, watching && ytdlp::is_downloading());
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hb_rs_page_context(token: u64, json: *const c_char) {
        ytdlp::on_page_context(token, &cstr_to_string(json));
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hb_rs_render_frame() -> bool {
        flush_cmds();
        let mut guard = runtime_slot().lock().unwrap();
        let Some(rt) = guard.as_mut() else {
            return false;
        };

        if rt.state.expire_toast() {
            rt.dirty = true;
        }
        if rt.state.screen == Screen::VideoPlayer && rt.state.player.tick_timers() {
            rt.dirty = true;
        }
        if rt.state.needs_scroll_frame() {
            rt.state.step_scroll();
            rt.dirty = true;
        }
        if !rt.pending_thumbs.is_empty() {
            for (k, px) in rt.pending_thumbs.drain() {
                rt.renderer.icon(&rt.gpu, &k, &px, THUMB_PX, THUMB_PX);
            }
            rt.dirty = true;
        }

        if rt.dirty {
            let sw = rt.state.width.round() as i32;
            let sh = rt.state.height.round() as i32;
            if sw > 0 && sh > 0 {
                rt.renderer.begin_frame();
                rt.batch.clear();
                draw_ui::draw_frame(&rt.gpu, &mut rt.renderer, &mut rt.batch, &mut rt.state);
                rt.renderer.draw(&rt.gpu, &rt.batch, (sw, sh));
            }
            rt.dirty = rt.renderer.wants_redraw();
        }

        let more = rt.dirty || rt.state.needs_scroll_frame() || rt.state.toast.is_some();
        let has_cmds = !rt.state.cmds.is_empty();
        drop(guard);
        if has_cmds {
            flush_cmds();
        }
        more || has_cmds
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hb_rs_touch(kind: i32, x: f32, y: f32) {
        with_rt(|rt| {
            rt.state.on_touch(kind, x, y, now_ms());
        });
        unsafe { hb_host_request_redraw() };
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hb_rs_back() {
        with_rt(|rt| rt.state.handle_back());
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hb_rs_background() {
        with_rt(|rt| {
            rt.state.save_session_snapshot();
            rt.state.store.save(&rt.data_dir);
        });
        IN_BACKGROUND.store(true, Ordering::Relaxed);
        TORRENTS_QUIET.store(TORRENTS.get().is_none(), Ordering::Relaxed);
        match TORRENTS.get() {
            Some(t) => t.background(),
            None => end_background_time(),
        }
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hb_rs_foreground() {
        IN_BACKGROUND.store(false, Ordering::Relaxed);
        with_torrents(|t| t.foreground());
    }

    /// A .torrent file handed over by another app, already copied to [path].
    #[unsafe(no_mangle)]
    pub extern "C" fn hb_rs_open_torrent_file(path: *const c_char) {
        let p = cstr_to_string(path);
        with_rt(|rt| rt.state.start_torrent_url(p));
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hb_rs_open_url(url: *const c_char) {
        let u = cstr_to_string(url);
        if u.is_empty() {
            return;
        }
        with_rt(|rt| rt.state.open_new_tab(u, false));
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hb_rs_url_text_changed(text: *const c_char) {
        let s = cstr_to_string(text);
        with_rt(|rt| rt.state.on_url_text_changed(s));
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hb_rs_url_submitted(text: *const c_char) {
        let s = cstr_to_string(text);
        with_rt(|rt| rt.state.navigate_active(&s));
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hb_rs_find_text_changed(text: *const c_char) {
        let s = cstr_to_string(text);
        with_rt(|rt| rt.state.on_find_query_changed(s));
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hb_rs_find_results(active: i32, total: i32) {
        with_rt(|rt| rt.state.on_find_results(active, total));
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hb_rs_page_started(tab_id: u64, url: *const c_char) {
        let u = cstr_to_string(url);
        with_rt(|rt| rt.state.on_page_started(tab_id, u));
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hb_rs_history_updated(
        tab_id: u64,
        url: *const c_char,
        can_back: bool,
        can_forward: bool,
    ) {
        let u = cstr_to_string(url);
        with_rt(|rt| rt.state.on_history_updated(tab_id, u, can_back, can_forward));
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hb_rs_page_progress(tab_id: u64, progress: i32) {
        with_rt(|rt| rt.state.on_page_progress(tab_id, progress));
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hb_rs_page_title(tab_id: u64, title: *const c_char) {
        let t = cstr_to_string(title);
        with_rt(|rt| rt.state.on_page_title(tab_id, t));
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hb_rs_page_finished(
        tab_id: u64,
        url: *const c_char,
        title: *const c_char,
        can_back: bool,
        can_forward: bool,
        has_ssl: bool,
        ssl_subject: *const c_char,
        ssl_issuer: *const c_char,
        ssl_valid_from: *const c_char,
        ssl_valid_to: *const c_char,
        ssl_sha256: *const c_char,
    ) {
        let u = cstr_to_string(url);
        let t = cstr_to_string(title);
        let ssl = if has_ssl {
            let fp = cstr_to_string(ssl_sha256);
            Some(SslInfo {
                host: browser_core::url::extract_host(&u),
                is_https: browser_core::url::is_https(&u),
                issued_to_cn: cstr_to_string(ssl_subject),
                issued_to_o: String::new(),
                issued_by_cn: cstr_to_string(ssl_issuer),
                issued_by_o: String::new(),
                valid_from: cstr_to_string(ssl_valid_from),
                valid_until: if fp.is_empty() { cstr_to_string(ssl_valid_to) } else { fp },
            })
        } else {
            None
        };
        with_rt(|rt| {
            rt.state.on_page_finished(tab_id, u, t, can_back, can_forward, ssl, now_ms());
        });
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hb_rs_tab_thumb(tab_id: u64, rgba: *const u8, len: usize) {
        let expected = (THUMB_PX * THUMB_PX * 4) as usize;
        if rgba.is_null() || len != expected {
            return;
        }
        let bytes = unsafe { std::slice::from_raw_parts(rgba, len) }.to_vec();
        with_rt(|rt| {
            if let Some(tab) = rt.state.tab_by_id_mut(tab_id) {
                tab.thumb_gen = tab.thumb_gen.wrapping_add(1);
                let key = tab.thumb_key();
                rt.pending_thumbs.insert(key, bytes);
            }
        });
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hb_rs_open_child_tab(parent_tab_id: u64, url: *const c_char) {
        let u = cstr_to_string(url);
        with_rt(|rt| rt.state.open_child_tab(parent_tab_id, u));
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hb_rs_open_popup_tab(parent_tab_id: u64, popup_token: u64) {
        with_rt(|rt| rt.state.open_popup_tab(parent_tab_id, popup_token));
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hb_rs_close_tab_by_id(tab_id: u64) {
        with_rt(|rt| rt.state.close_tab_by_id(tab_id));
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hb_rs_long_press_link(url: *const c_char, is_image: bool) {
        let u = cstr_to_string(url);
        if u.is_empty() {
            return;
        }
        with_rt(|rt| {
            rt.state.overlay = browser_core::ui::Overlay::LinkContext { url: u, is_image };
            rt.state.sync_webview_layout();
        });
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hb_rs_download_requested(
        url: *const c_char,
        filename: *const c_char,
        mime: *const c_char,
        blob_token: u64,
    ) {
        let u = cstr_to_string(url);
        let f = cstr_to_string(filename);
        let m = cstr_to_string(mime);
        with_rt(|rt| rt.state.on_download_requested(u, f, m, now_ms(), blob_token));
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hb_rs_download_progress(
        id: u64,
        done: u64,
        total: u64,
        path: *const c_char,
        status: i32,
        err: *const c_char,
    ) {
        let p = cstr_to_string(path);
        let e = cstr_to_string(err);
        let st = match status {
            0 => DownloadStatus::Active,
            1 => DownloadStatus::Done,
            2 => DownloadStatus::Failed,
            _ => DownloadStatus::Cancelled,
        };
        let err_opt = if e.is_empty() { None } else { Some(e) };
        with_rt(|rt| rt.state.on_download_progress(id, done, total, p, st, err_opt));
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hb_rs_picker_selection(label: *const c_char) {
        let l = cstr_to_string(label);
        with_rt(|rt| rt.state.on_picker_selection(l));
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hb_rs_picker_committed(selector: *const c_char) {
        let s = cstr_to_string(selector);
        with_rt(|rt| rt.state.on_picker_committed(s));
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hb_rs_suggestions_loaded(query: *const c_char, body: *const c_char) {
        let q = cstr_to_string(query);
        let b = cstr_to_string(body);
        let items = parse_opensearch_suggestions(&b);
        with_rt(|rt| rt.state.on_remote_suggestions(&q, items));
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hb_rs_dialog_result(kind: i32, a: *const c_char, b: *const c_char) {
        let sa = cstr_to_string(a);
        let sb = cstr_to_string(b);
        with_rt(|rt| rt.state.on_dialog_result(kind, sa, sb, now_ms()));
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hb_rs_video_state(tab_id: u64, json: *const c_char) {
        let raw = cstr_to_string(json);
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) else {
            return;
        };
        let vs = VideoState {
            tab_id,
            playing: v["playing"].as_bool().unwrap_or(false),
            time: v["time"].as_f64().unwrap_or(0.0),
            duration: v["duration"].as_f64().unwrap_or(-1.0),
            rate: v["rate"].as_f64().unwrap_or(1.0) as f32,
            title: v["title"].as_str().unwrap_or("").to_string(),
            page_url: v["page"].as_str().unwrap_or("").to_string(),
            src_url: v["src"].as_str().unwrap_or("").to_string(),
            fullscreen: v["fullscreen"].as_bool().unwrap_or(false),
        };
        with_rt(|rt| rt.state.on_video_state(vs));
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hb_rs_sniffed_stream(tab_id: u64, url: *const c_char) {
        let u = cstr_to_string(url);
        let path = u.split(['?', '#']).next().unwrap_or("").to_ascii_lowercase();
        // Not the video itself: subtitles, and small clips pages load for previews
        if ["subtitle", "caption", "preview", "thumb", "sprite", "teaser"].iter().any(|w| path.contains(w)) {
            return;
        }
        let is_list = |l: &str| l.split(['?', '#']).next().unwrap_or("").to_ascii_lowercase().ends_with(".m3u8");
        with_rt(|rt| {
            let Some(page) = rt.state.tabs.iter().find(|t| t.id == tab_id).map(|t| t.url.clone()) else { return };
            let seen = rt.sniffed_streams.entry(tab_id).or_default();
            if seen.0 != page {
                *seen = (page, Vec::new());
            }
            // The first playlist names the whole video; the ones after it, and pieces, are parts of it
            let first = seen.1.is_empty() || (is_list(&u) && !seen.1.iter().any(|l| is_list(l)));
            if first {
                seen.1.insert(0, u.clone());
            } else if is_list(&u) && seen.1.len() < 4 && !seen.1.contains(&u) {
                seen.1.push(u.clone());
            }
            if first {
                rt.state.on_sniffed_stream(tab_id, u);
            }
        });
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hb_rs_player_status(
        playing: bool,
        pos_ms: i64,
        dur_ms: i64,
        vw: u32,
        vh: u32,
        err: *const c_char,
    ) {
        let e = cstr_to_string(err);
        with_rt(|rt| rt.state.on_player_status(playing, pos_ms, dur_ms, vw, vh, e));
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hb_rs_player_completed() {
        with_rt(|rt| rt.state.on_player_completed());
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hb_rs_toast(msg: *const c_char) {
        let m = cstr_to_string(msg);
        with_rt(|rt| rt.state.toast(m));
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hb_rs_should_block_page(url: *const c_char, from_url: *const c_char) -> bool {
        if !ADBLOCK_ON.load(Ordering::Relaxed) || !POPUPS_ON.load(Ordering::Relaxed) {
            return false;
        }
        let u = cstr_to_string(url);
        let f = cstr_to_string(from_url);
        let blocked = jellyblock::BLOCKER.should_block_page(&u, &f);
        if blocked {
            with_rt(|rt| {
                if let Some(t) = rt.state.active() {
                    let id = t.id;
                    rt.state.on_ad_blocked(id);
                }
            });
        }
        blocked
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hb_rs_hide_css_for_url(url: *const c_char) -> *mut c_char {
        let u = cstr_to_string(url);
        let mut css = jellyblock::ELEMENT_RULES.hide_css(&u);
        if ADBLOCK_ON.load(Ordering::Relaxed) {
            let list_css = jellyblock::BLOCKER.hide_css(&u);
            if !list_css.is_empty() {
                css.push_str(&list_css);
            }
        }
        if css.is_empty() {
            return std::ptr::null_mut();
        }
        to_cstring(&css).into_raw()
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hb_rs_free_str(s: *mut c_char) {
        if !s.is_null() {
            unsafe {
                let _ = CString::from_raw(s);
            }
        }
    }
}

#[cfg(target_os = "ios")]
fn main() {
    ios_app::entry();
}
