//! Android JNI + OpenGL ES 3.0 + in-process `jellyblock` entrypoint for Holo Browser (`dev.jellyholo.browser`).

#![cfg(target_os = "android")]

mod draw_ui;
mod vsync;

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use jni::objects::{Global, JByteArray, JClass, JObject, JObjectArray, JString, JValue};
use jni::sys::{jboolean, jfloat, jint, jlong, jstring};
use jni::{jni_sig, jni_str, EnvUnowned, JavaVM};
use ndk_sys::ANativeWindow;

use browser_core::store::{
    is_list_due, looks_like_filter_list, parse_list_expiry_ms, parse_list_title, BrowserStore,
    DownloadStatus,
};
use browser_core::suggestions::parse_opensearch_suggestions;
use browser_core::ui::{AppCmd, BrowserState, Overlay, Screen, SslInfo, VideoFormat, VideoState};
use browser_draw::batch::Batch;
use browser_platform::gl_surface::GlSurface;
use browser_platform::render::{Renderer, RendererConfig};
use browser_platform::video_pass::VideoPass;

use crate::draw_ui::THUMB_PX;

static ADBLOCK_ON: AtomicBool = AtomicBool::new(true);
static POPUPS_ON: AtomicBool = AtomicBool::new(true);
static WANT_VSYNC: AtomicBool = AtomicBool::new(false);
static DATA_DIR: OnceLock<Mutex<PathBuf>> = OnceLock::new();

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn data_dir_get() -> PathBuf {
    DATA_DIR
        .get_or_init(|| Mutex::new(PathBuf::from("/data/local/tmp")))
        .lock()
        .unwrap()
        .clone()
}

enum Msg {
    Init {
        data_dir: PathBuf,
        density: f32,
        activity: Global<JObject<'static>>,
        initial_url: Option<String>,
    },
    SurfaceReady(usize),
    SurfaceDestroyed,
    Insets { top: f32, bottom: f32 },
    Touch { kind: i32, x: f32, y: f32 },
    Back,
    NewIntentUrl(String),
    OpenChildTab { parent_tab_id: u64, url: String },
    OpenPopupTab { parent_tab_id: u64, popup_token: u64 },
    CloseTabById(u64),
    AppBackground,
    UrlTextChanged(String),
    UrlSubmitted(String),
    FindTextChanged(String),
    FindResults { active: i32, total: i32 },
    PageStarted { tab_id: u64, url: String },
    HistoryUpdated { tab_id: u64, url: String, can_back: bool, can_forward: bool },
    PageProgress { tab_id: u64, progress: i32 },
    PageTitle { tab_id: u64, title: String },
    PageFinished {
        tab_id: u64,
        url: String,
        title: String,
        can_back: bool,
        can_forward: bool,
        ssl: Option<SslInfo>,
    },
    TabThumb { tab_id: u64, rgba: Vec<u8> },
    LongPressLink { url: String, is_image: bool },
    DownloadRequested { url: String, filename: String, mime: String, blob_token: u64 },
    DownloadProgress {
        id: u64,
        done: u64,
        total: u64,
        path: String,
        status: DownloadStatus,
        error: Option<String>,
    },
    PickerSelection(String),
    PickerCommitted(String),
    AdBlocked(u64),
    BlockListsUpdated {
        results: Vec<(String, Option<String>, Option<u64>, Option<String>)>,
        compiled: bool,
    },
    SuggestionsLoaded { query: String, body: String },
    Toast(String),
    UpdateStatus { status: String, toast: String },
    DialogResult { kind: i32, a: String, b: String },
    TorrentStats(String),
    VideoFormats { page_url: String, title: String, formats_json: String, error: String },
    VideoStateUpdate(VideoState),
    VideoFrameAvailable,
    PlayerStatus { playing: bool, pos_ms: i64, dur_ms: i64, vw: u32, vh: u32, error: String },
    PlayerCompleted,
    YtDlpStreamResolved { page_url: String, title: String, stream_url: String, error: String },
    SniffedStream { tab_id: u64, url: String },
    TryTakeoverFullscreen(u64),
    WebFullscreenEntered { tab_id: u64, title: String, brightness: f32, volume: f32 },
    WebFullscreenExited,
    Vsync,
}

struct Engine {
    queue: Arc<(Mutex<VecDeque<Msg>>, Condvar)>,
}

static ENGINE: OnceLock<Engine> = OnceLock::new();

fn send(msg: Msg) {
    if let Some(eng) = ENGINE.get() {
        let (lock, cv) = &*eng.queue;
        let mut q = lock.lock().unwrap();
        q.push_back(msg);
        cv.notify_one();
    }
}

fn ensure_engine(vm: JavaVM) {
    ENGINE.get_or_init(|| {
        let logger = android_logger::AndroidLogger::new(
            android_logger::Config::default()
                .with_max_level(log::LevelFilter::Info)
                .with_tag("holobrowser"),
        );
        if log::set_logger(Box::leak(Box::new(logger))).is_ok() {
            log::set_max_level(log::LevelFilter::Info);
        }
        let queue = Arc::new((Mutex::new(VecDeque::<Msg>::new()), Condvar::new()));
        let q = queue.clone();
        let vm_bg = vm.clone();
        thread::Builder::new()
            .name("browser-gl".into())
            .spawn(move || gl_thread(vm_bg, q))
            .expect("browser-gl thread");
        Engine { queue }
    });
}

fn gl_thread(vm: JavaVM, queue: Arc<(Mutex<VecDeque<Msg>>, Condvar)>) {
    unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, -8) };
    let native_vsync = vsync::start(&WANT_VSYNC, |_| send(Msg::Vsync));
    let mut data_dir = PathBuf::from("/data/local/tmp");
    let mut activity: Option<Global<JObject<'static>>> = None;

    let mut window: *mut ANativeWindow = std::ptr::null_mut();
    let mut gfx: Option<GlSurface> = None;
    let mut renderer: Option<Renderer> = None;
    let mut video_pass: Option<VideoPass> = None;
    let mut video_st_mat: [f32; 16] = [
        1.0, 0.0, 0.0, 0.0,
        0.0, 1.0, 0.0, 0.0,
        0.0, 0.0, 1.0, 0.0,
        0.0, 0.0, 0.0, 1.0,
    ];
    let mut video_frame_pending = false;
    let mut has_video_frame = false;
    let mut video_tex_bound = false;
    let mut batch = Batch::new();

    let mut state = BrowserState::new(BrowserStore::default());
    let mut last_insets: Option<(f32, f32)> = None;
    let mut pending_thumbs: HashMap<String, Vec<u8>> = HashMap::new();
    let mut dirty = false;

    loop {
        let fling = state.needs_scroll_frame();
        if fling && native_vsync {
            WANT_VSYNC.store(true, Ordering::Release);
            vsync::request();
        } else {
            WANT_VSYNC.store(false, Ordering::Release);
        }
        let mut vsync_tick = false;
        let msgs: Vec<Msg> = {
            let (lock, cv) = &*queue;
            let mut q = lock.lock().unwrap();
            if q.is_empty() && !dirty && (!fling || native_vsync) {
                let wait_ms = if fling && native_vsync {
                    16
                } else if state.screen == Screen::VideoPlayer || state.toast.is_some() {
                    200
                } else {
                    1000
                };
                q = cv.wait_timeout(q, Duration::from_millis(wait_ms)).unwrap().0;
            }
            q.drain(..).collect()
        };

        for msg in msgs {
            match msg {
                Msg::Init { data_dir: dd, density, activity: act, initial_url } => {
                    data_dir = dd.clone();
                    *DATA_DIR.get_or_init(|| Mutex::new(dd.clone())).lock().unwrap() = dd.clone();
                    activity = Some(act);
                    video_tex_bound = false;
                    video_frame_pending = false;
                    has_video_frame = false;

                    let store = BrowserStore::load(&data_dir);
                    ADBLOCK_ON.store(store.settings.adblock_enabled, Ordering::Relaxed);
                    POPUPS_ON.store(store.settings.block_popups, Ordering::Relaxed);
                    store.sync_element_rules_to_engine();

                    // Load pre-compiled adblock engine from disk if present
                    let engine_path = data_dir.join("adblock_engine.dat");
                    let mut loaded = false;
                    if let Ok(bytes) = std::fs::read(&engine_path) {
                        if jellyblock::BLOCKER.load(&bytes) {
                            loaded = true;
                            log::info!("adblock: loaded cached engine ({} bytes)", bytes.len());
                        }
                    }

                    state = BrowserState::new(store);
                    state.density = density.max(1.0);
                    if let Some((top, bottom)) = last_insets {
                        state.top_ins = top;
                        state.bot_ins = bottom;
                    }
                    state.blocklist_ready = loaded;
                    state.bootstrap_initial_tabs(initial_url);

                    // Auto-update due filter lists in background on launch
                    let now = now_ms();
                    if state.store.settings.adblock_enabled
                        && (!loaded || state.store.block_lists.iter().any(|l| is_list_due(l, now)))
                    {
                        state.blocklist_updating = true;
                        state.cmds.push(AppCmd::UpdateBlockLists);
                    }
                    dirty = true;
                }
                Msg::SurfaceReady(ptr) => {
                    let new_win = ptr as *mut ANativeWindow;
                    if !window.is_null() && window != new_win {
                        unsafe { ndk_sys::ANativeWindow_release(window) };
                    }
                    window = new_win;
                    if !window.is_null() {
                        match &mut gfx {
                            None => match unsafe { GlSurface::new(window) } {
                                Ok(g) => {
                                    let cfg = RendererConfig {
                                        image_atlas: (1024, 512),
                                        image_atlas_max_h: 2048,
                                        glyph_atlas: (1024, 1024),
                                    };
                                    let mut r = Renderer::new(g.gl(), cfg);
                                    r.load_fonts();
                                    let vp = VideoPass::new(g.gl());
                                    let oes_id = vp.tex_id() as i32;
                                    let (w, h) = g.size();
                                    if w > 0 && h > 0 {
                                        state.width = w as f32;
                                        state.height = h as f32;
                                    }
                                    gfx = Some(g);
                                    renderer = Some(r);
                                    video_pass = Some(vp);
                                    if let Some(act) = &activity {
                                        notify_video_tex_ready(&vm, act, oes_id);
                                        video_tex_bound = true;
                                    }
                                }
                                Err(e) => log::error!("GlSurface::new failed: {e}"),
                            },
                            Some(g) => {
                                if let Err(e) = unsafe { g.resume(window) } {
                                    log::error!("GlSurface::resume failed: {e}");
                                } else {
                                    let (w, h) = g.size();
                                    if w > 0 && h > 0 {
                                        state.width = w as f32;
                                        state.height = h as f32;
                                    }
                                    if !video_tex_bound {
                                        if let (Some(vp), Some(act)) = (&video_pass, &activity) {
                                            notify_video_tex_ready(&vm, act, vp.tex_id() as i32);
                                            video_tex_bound = true;
                                        }
                                    }
                                }
                            }
                        }
                        state.sync_webview_layout();
                        dirty = true;
                    }
                }
                Msg::SurfaceDestroyed => {
                    if let Some(g) = &mut gfx {
                        g.suspend();
                    }
                    if !window.is_null() {
                        unsafe { ndk_sys::ANativeWindow_release(window) };
                        window = std::ptr::null_mut();
                    }
                }
                Msg::Insets { top, bottom } => {
                    last_insets = Some((top, bottom));
                    state.top_ins = top;
                    state.bot_ins = bottom;
                    state.sync_webview_layout();
                    dirty = true;
                }
                Msg::Touch { kind, x, y } => {
                    state.on_touch(kind, x, y, now_ms());
                    dirty = true;
                }
                Msg::Back => {
                    state.handle_back();
                    dirty = true;
                }
                Msg::NewIntentUrl(url) => {
                    if !url.trim().is_empty() {
                        state.open_new_tab(url, false);
                        dirty = true;
                    }
                }
                Msg::OpenChildTab { parent_tab_id, url } => {
                    if !url.trim().is_empty() {
                        state.open_child_tab(parent_tab_id, url);
                        dirty = true;
                    }
                }
                Msg::OpenPopupTab { parent_tab_id, popup_token } => {
                    state.open_popup_tab(parent_tab_id, popup_token);
                    dirty = true;
                }
                Msg::CloseTabById(tab_id) => {
                    state.close_tab_by_id(tab_id);
                    dirty = true;
                }
                Msg::AppBackground => {
                    state.save_session_snapshot();
                    state.store.save(&data_dir);
                }
                Msg::UrlTextChanged(text) => {
                    state.on_url_text_changed(text);
                    dirty = true;
                }
                Msg::UrlSubmitted(text) => {
                    state.navigate_active(&text);
                    dirty = true;
                }
                Msg::FindTextChanged(text) => {
                    state.on_find_query_changed(text);
                    dirty = true;
                }
                Msg::FindResults { active, total } => {
                    state.on_find_results(active, total);
                    dirty = true;
                }
                Msg::PageStarted { tab_id, url } => {
                    state.on_page_started(tab_id, url);
                    dirty = true;
                }
                Msg::HistoryUpdated { tab_id, url, can_back, can_forward } => {
                    state.on_history_updated(tab_id, url, can_back, can_forward);
                    dirty = true;
                }
                Msg::PageProgress { tab_id, progress } => {
                    state.on_page_progress(tab_id, progress);
                    dirty = true;
                }
                Msg::PageTitle { tab_id, title } => {
                    state.on_page_title(tab_id, title);
                    dirty = true;
                }
                Msg::PageFinished { tab_id, url, title, can_back, can_forward, ssl } => {
                    state.on_page_finished(tab_id, url, title, can_back, can_forward, ssl, now_ms());
                    dirty = true;
                }
                Msg::TabThumb { tab_id, rgba } => {
                    if rgba.len() == (THUMB_PX * THUMB_PX * 4) as usize {
                        if let Some(tab) = state.tab_by_id_mut(tab_id) {
                            let old_key = tab.thumb_key();
                            if let Some(r) = &mut renderer {
                                r.forget_icon(&old_key);
                            }
                            tab.thumb_gen += 1;
                            pending_thumbs.insert(tab.thumb_key(), rgba);
                            dirty = true;
                        }
                    }
                }
                Msg::LongPressLink { url, is_image } => {
                    if !url.is_empty() {
                        state.overlay = Overlay::LinkContext { url, is_image };
                        state.sync_webview_layout();
                        dirty = true;
                    }
                }
                Msg::DownloadRequested { url, filename, mime, blob_token } => {
                    state.on_download_requested(url, filename, mime, now_ms(), blob_token);
                    dirty = true;
                }
                Msg::DownloadProgress { id, done, total, path, status, error } => {
                    state.on_download_progress(id, done, total, path, status, error);
                    dirty = true;
                }
                Msg::PickerSelection(label) => {
                    state.on_picker_selection(label);
                    dirty = true;
                }
                Msg::PickerCommitted(selector) => {
                    state.on_picker_committed(selector);
                    dirty = true;
                }
                Msg::AdBlocked(tab_id) => {
                    state.on_ad_blocked(tab_id);
                    dirty = true;
                }
                Msg::BlockListsUpdated { results, compiled } => {
                    let now = now_ms();
                    for (id, title, expiry, err) in results {
                        if let Some(l) = state.store.block_lists.iter_mut().find(|l| l.id == id) {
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
                    state.blocklist_updating = false;
                    if compiled {
                        state.blocklist_ready = true;
                        state.toast("Adblock filters updated");
                    }
                    state.store.save(&data_dir);
                    dirty = true;
                }
                Msg::SuggestionsLoaded { query, body } => {
                    let items = parse_opensearch_suggestions(&body);
                    state.on_remote_suggestions(&query, items);
                    dirty = true;
                }
                Msg::Toast(msg) => {
                    state.toast(msg);
                    dirty = true;
                }
                Msg::UpdateStatus { status, toast } => {
                    state.update_status = status;
                    if !toast.is_empty() {
                        state.toast(toast);
                    }
                    dirty = true;
                }
                Msg::DialogResult { kind, a, b } => {
                    state.on_dialog_result(kind, a, b, now_ms());
                    dirty = true;
                }
                Msg::TorrentStats(json) => {
                    state.on_torrent_stats_json(&json);
                    dirty = true;
                }
                Msg::VideoFormats { page_url, title, formats_json, error } => {
                    let formats: Vec<VideoFormat> =
                        serde_json::from_str(&formats_json).unwrap_or_default();
                    let err = if error.trim().is_empty() { None } else { Some(error) };
                    state.on_video_formats(page_url, title, formats, err);
                    dirty = true;
                }
                Msg::VideoStateUpdate(vs) => {
                    state.on_video_state(vs);
                    dirty = true;
                }
                Msg::VideoFrameAvailable => {
                    if state.screen == Screen::VideoPlayer && !state.player.source_url.is_empty() {
                        video_frame_pending = true;
                        has_video_frame = true;
                        dirty = true;
                    }
                }
                Msg::PlayerStatus { playing, pos_ms, dur_ms, vw, vh, error } => {
                    state.on_player_status(playing, pos_ms, dur_ms, vw, vh, error);
                    dirty = true;
                }
                Msg::PlayerCompleted => {
                    state.on_player_completed();
                    dirty = true;
                }
                Msg::YtDlpStreamResolved { page_url, title, stream_url, error } => {
                    state.on_ytdlp_stream_resolved(page_url, title, stream_url, error);
                    dirty = true;
                }
                Msg::SniffedStream { tab_id, url } => {
                    state.on_sniffed_stream(tab_id, url);
                    if state.overlay == Overlay::Menu {
                        dirty = true;
                    }
                }
                Msg::TryTakeoverFullscreen(tab_id) => {
                    if state.try_takeover_fullscreen(tab_id) {
                        has_video_frame = false;
                        video_frame_pending = false;
                        dirty = true;
                    }
                }
                Msg::WebFullscreenEntered { tab_id, title, brightness, volume } => {
                    state.on_web_fullscreen_entered(tab_id, title, brightness, volume);
                    has_video_frame = false;
                    video_frame_pending = false;
                    dirty = true;
                }
                Msg::WebFullscreenExited => {
                    state.on_web_fullscreen_exited();
                    dirty = true;
                }
                Msg::Vsync => {
                    vsync_tick = true;
                }
            }
        }

        // Sync atomic flags for lock-free WebView IO thread checks
        ADBLOCK_ON.store(state.store.settings.adblock_enabled, Ordering::Relaxed);
        POPUPS_ON.store(state.store.settings.block_popups, Ordering::Relaxed);

        if state.expire_toast() {
            dirty = true;
        }
        if state.screen == Screen::VideoPlayer && state.player.tick_timers() {
            dirty = true;
        }
        if state.needs_scroll_frame() && (vsync_tick || !native_vsync) {
            state.step_scroll();
            dirty = true;
        }

        // Drain & execute commands on Java host
        if !state.cmds.is_empty() {
            let cmds: Vec<AppCmd> = state.cmds.drain(..).collect();
            for cmd in cmds {
                if matches!(cmd, AppCmd::PlayerOpen { .. } | AppCmd::PlayerClose | AppCmd::YtDlpResolveStream { .. }) {
                    has_video_frame = false;
                    video_frame_pending = false;
                }
                if matches!(cmd, AppCmd::SaveStore) {
                    state.store.save(&data_dir);
                } else if matches!(cmd, AppCmd::UpdateBlockLists) {
                    if let Some(act) = &activity {
                        dispatch_blocklist_update(&vm, act, &state.store);
                    }
                } else if let Some(act) = &activity {
                    dispatch_cmd(&vm, act, cmd);
                }
            }
        }

        // Upload any newly captured tab thumbnails
        if let (Some(g), Some(r)) = (&mut gfx, &mut renderer) {
            if g.has_surface() && !pending_thumbs.is_empty() {
                for (k, px) in pending_thumbs.drain() {
                    r.icon(g.gl(), &k, &px, THUMB_PX, THUMB_PX);
                }
                dirty = true;
            }
        }

        // Render frame
        if dirty {
            if let (Some(g), Some(r)) = (&mut gfx, &mut renderer) {
                if g.has_surface() {
                    if !window.is_null() && unsafe { g.outgrown(window) } {
                        let _ = unsafe { g.resume(window) };
                        let (w, h) = g.size();
                        if w > 0 && h > 0 {
                            state.width = w as f32;
                            state.height = h as f32;
                            state.sync_webview_layout();
                        }
                    }
                    let (sw, sh) = g.size();
                    if sw > 0 && sh > 0 {
                        state.width = sw as f32;
                        state.height = sh as f32;
                        let is_player = state.screen == Screen::VideoPlayer;
                        let is_web_fs = is_player && state.player.web_tab_id.is_some();
                        let draw_video = is_player && !is_web_fs && has_video_frame;
                        if draw_video {
                            if video_frame_pending {
                                video_frame_pending = false;
                                if let Some(act) = &activity {
                                    update_video_tex_image(&vm, act, &mut video_st_mat);
                                }
                            }
                            if let Some(vp) = &video_pass {
                                let vrect = state.player.video_rect(sw as f32, sh as f32);
                                vp.draw(g.gl(), vrect, (sw, sh), &video_st_mat);
                            }
                        } else if is_player && !is_web_fs {
                            unsafe {
                                use glow::HasContext;
                                g.gl().viewport(0, 0, sw, sh);
                                g.gl().clear_color(0.0, 0.0, 0.0, 1.0);
                                g.gl().clear(glow::COLOR_BUFFER_BIT);
                            }
                        }
                        r.begin_frame();
                        batch.clear();
                        draw_ui::draw_frame(g.gl(), r, &mut batch, &mut state);
                        r.draw_layer(g.gl(), &batch, (sw, sh), !draw_video && (!is_player || is_web_fs));
                        let _ = g.swap();
                        dirty = r.wants_redraw();
                    } else {
                        dirty = false;
                    }
                } else {
                    dirty = false;
                }
            } else {
                dirty = false;
            }
        }
    }
}

fn notify_video_tex_ready(vm: &JavaVM, act: &Global<JObject<'static>>, tex_id: i32) {
    let _ = vm.attach_current_thread(|env| -> jni::errors::Result<()> {
        env.call_method(
            act.as_obj(),
            jni_str!("onVideoTextureReady"),
            jni_sig!("(I)V"),
            &[JValue::Int(tex_id)],
        )?;
        Ok(())
    });
}

fn update_video_tex_image(vm: &JavaVM, act: &Global<JObject<'static>>, out_mat: &mut [f32; 16]) {
    let _ = vm.attach_current_thread(|env| -> jni::errors::Result<()> {
        let arr = env.new_float_array(16)?;
        let ok = env
            .call_method(
                act.as_obj(),
                jni_str!("onUpdateVideoTexImage"),
                jni_sig!("([F)Z"),
                &[JValue::Object(&arr)],
            )?
            .z()?;
        if ok {
            arr.get_region(env, 0, out_mat)?;
        }
        Ok(())
    });
}

fn dispatch_blocklist_update(vm: &JavaVM, act: &Global<JObject<'static>>, store: &BrowserStore) {
    let ids: Vec<String> = store.block_lists.iter().filter(|l| l.enabled).map(|l| l.id.clone()).collect();
    let urls: Vec<String> = store.block_lists.iter().filter(|l| l.enabled).map(|l| l.url.clone()).collect();
    let ids_joined = ids.join("\n");
    let urls_joined = urls.join("\n");
    let _ = vm.attach_current_thread(|env| -> jni::errors::Result<()> {
        let jids = env.new_string(&ids_joined)?;
        let jurls = env.new_string(&urls_joined)?;
        env.call_method(
            act.as_obj(),
            jni_str!("onUpdateBlockLists"),
            jni_sig!("(Ljava/lang/String;Ljava/lang/String;)V"),
            &[JValue::Object(&jids), JValue::Object(&jurls)],
        )?;
        Ok(())
    });
}

fn dispatch_cmd(vm: &JavaVM, act: &Global<JObject<'static>>, cmd: AppCmd) {
    let _ = vm.attach_current_thread(|env| -> jni::errors::Result<()> {
        let obj = act.as_obj();
        match cmd {
            AppCmd::SyncWebViewLayout { visible, interactive, top_px, bottom_px } => {
                env.call_method(
                    obj,
                    jni_str!("onSyncWebViewLayout"),
                    jni_sig!("(ZZII)V"),
                    &[
                        JValue::Bool(visible),
                        JValue::Bool(interactive),
                        JValue::Int(top_px),
                        JValue::Int(bottom_px),
                    ],
                )?;
            }
            AppCmd::CreateWebView { tab_id, incognito, desktop, url } => {
                let jurl = env.new_string(&url)?;
                env.call_method(
                    obj,
                    jni_str!("onCreateWebView"),
                    jni_sig!("(JZZLjava/lang/String;)V"),
                    &[
                        JValue::Long(tab_id as i64),
                        JValue::Bool(incognito),
                        JValue::Bool(desktop),
                        JValue::Object(&jurl),
                    ],
                )?;
            }
            AppCmd::AttachPopupWebView { tab_id, popup_token, incognito, desktop } => {
                env.call_method(
                    obj,
                    jni_str!("onAttachPopupWebView"),
                    jni_sig!("(JJZZ)V"),
                    &[
                        JValue::Long(tab_id as i64),
                        JValue::Long(popup_token as i64),
                        JValue::Bool(incognito),
                        JValue::Bool(desktop),
                    ],
                )?;
            }
            AppCmd::SwitchWebView { tab_id } => {
                env.call_method(obj, jni_str!("onSwitchWebView"), jni_sig!("(J)V"), &[JValue::Long(tab_id as i64)])?;
            }
            AppCmd::CloseWebView { tab_id } => {
                env.call_method(obj, jni_str!("onCloseWebView"), jni_sig!("(J)V"), &[JValue::Long(tab_id as i64)])?;
            }
            AppCmd::LoadUrl { tab_id, url } => {
                let jurl = env.new_string(&url)?;
                env.call_method(
                    obj,
                    jni_str!("onLoadUrl"),
                    jni_sig!("(JLjava/lang/String;)V"),
                    &[JValue::Long(tab_id as i64), JValue::Object(&jurl)],
                )?;
            }
            AppCmd::GoBack(id) => {
                env.call_method(obj, jni_str!("onGoBack"), jni_sig!("(J)V"), &[JValue::Long(id as i64)])?;
            }
            AppCmd::GoForward(id) => {
                env.call_method(obj, jni_str!("onGoForward"), jni_sig!("(J)V"), &[JValue::Long(id as i64)])?;
            }
            AppCmd::Reload(id) => {
                env.call_method(obj, jni_str!("onReload"), jni_sig!("(J)V"), &[JValue::Long(id as i64)])?;
            }
            AppCmd::StopLoading(id) => {
                env.call_method(obj, jni_str!("onStopLoading"), jni_sig!("(J)V"), &[JValue::Long(id as i64)])?;
            }
            AppCmd::SetDesktopMode { tab_id, enabled } => {
                env.call_method(
                    obj,
                    jni_str!("onSetDesktopMode"),
                    jni_sig!("(JZ)V"),
                    &[JValue::Long(tab_id as i64), JValue::Bool(enabled)],
                )?;
            }
            AppCmd::ApplyWebSettings { js, third_party_cookies, force_dark, do_not_track } => {
                env.call_method(
                    obj,
                    jni_str!("onApplyWebSettings"),
                    jni_sig!("(ZZZZ)V"),
                    &[
                        JValue::Bool(js),
                        JValue::Bool(third_party_cookies),
                        JValue::Bool(force_dark),
                        JValue::Bool(do_not_track),
                    ],
                )?;
            }
            AppCmd::CaptureTabThumb(id) => {
                env.call_method(obj, jni_str!("onCaptureTabThumb"), jni_sig!("(J)V"), &[JValue::Long(id as i64)])?;
            }
            AppCmd::ShowUrlInput { show, initial_text, select_all, top_px, height_px, left_px, right_px } => {
                let jtxt = env.new_string(&initial_text)?;
                env.call_method(
                    obj,
                    jni_str!("onShowUrlInput"),
                    jni_sig!("(ZLjava/lang/String;ZIIII)V"),
                    &[
                        JValue::Bool(show),
                        JValue::Object(&jtxt),
                        JValue::Bool(select_all),
                        JValue::Int(top_px),
                        JValue::Int(height_px),
                        JValue::Int(left_px),
                        JValue::Int(right_px),
                    ],
                )?;
            }
            AppCmd::ShowFindInput { show, initial_text, top_px, height_px, left_px, right_px } => {
                let jtxt = env.new_string(&initial_text)?;
                env.call_method(
                    obj,
                    jni_str!("onShowFindInput"),
                    jni_sig!("(ZLjava/lang/String;IIII)V"),
                    &[
                        JValue::Bool(show),
                        JValue::Object(&jtxt),
                        JValue::Int(top_px),
                        JValue::Int(height_px),
                        JValue::Int(left_px),
                        JValue::Int(right_px),
                    ],
                )?;
            }
            AppCmd::FindInPage { tab_id, query } => {
                let jq = env.new_string(&query)?;
                env.call_method(
                    obj,
                    jni_str!("onFindInPage"),
                    jni_sig!("(JLjava/lang/String;)V"),
                    &[JValue::Long(tab_id as i64), JValue::Object(&jq)],
                )?;
            }
            AppCmd::FindNext { tab_id, forward } => {
                env.call_method(
                    obj,
                    jni_str!("onFindNext"),
                    jni_sig!("(JZ)V"),
                    &[JValue::Long(tab_id as i64), JValue::Bool(forward)],
                )?;
            }
            AppCmd::ClearFind(id) => {
                env.call_method(obj, jni_str!("onClearFind"), jni_sig!("(J)V"), &[JValue::Long(id as i64)])?;
            }
            AppCmd::StartElementPicker(id) => {
                env.call_method(obj, jni_str!("onStartElementPicker"), jni_sig!("(J)V"), &[JValue::Long(id as i64)])?;
            }
            AppCmd::PickerBigger(id) => {
                env.call_method(obj, jni_str!("onPickerBigger"), jni_sig!("(J)V"), &[JValue::Long(id as i64)])?;
            }
            AppCmd::PickerSmaller(id) => {
                env.call_method(obj, jni_str!("onPickerSmaller"), jni_sig!("(J)V"), &[JValue::Long(id as i64)])?;
            }
            AppCmd::PickerCommit(id) => {
                env.call_method(obj, jni_str!("onPickerCommit"), jni_sig!("(J)V"), &[JValue::Long(id as i64)])?;
            }
            AppCmd::StopElementPicker(id) => {
                env.call_method(obj, jni_str!("onStopElementPicker"), jni_sig!("(J)V"), &[JValue::Long(id as i64)])?;
            }
            AppCmd::InjectHideCss { tab_id, css } => {
                let jcss = env.new_string(&css)?;
                env.call_method(
                    obj,
                    jni_str!("onInjectHideCss"),
                    jni_sig!("(JLjava/lang/String;)V"),
                    &[JValue::Long(tab_id as i64), JValue::Object(&jcss)],
                )?;
            }
            AppCmd::FetchSuggestions { query, engine_url } => {
                let jq = env.new_string(&query)?;
                let ju = env.new_string(&engine_url)?;
                env.call_method(
                    obj,
                    jni_str!("onFetchSuggestions"),
                    jni_sig!("(Ljava/lang/String;Ljava/lang/String;)V"),
                    &[JValue::Object(&jq), JValue::Object(&ju)],
                )?;
            }
            AppCmd::StartDownload { id, url, filename, mime, blob_token } => {
                let ju = env.new_string(&url)?;
                let jf = env.new_string(&filename)?;
                let jm = env.new_string(&mime)?;
                env.call_method(
                    obj,
                    jni_str!("onStartDownload"),
                    jni_sig!("(JLjava/lang/String;Ljava/lang/String;Ljava/lang/String;J)V"),
                    &[
                        JValue::Long(id as i64),
                        JValue::Object(&ju),
                        JValue::Object(&jf),
                        JValue::Object(&jm),
                        JValue::Long(blob_token as i64),
                    ],
                )?;
            }
            AppCmd::ForgetManagedDownload(id) => {
                env.call_method(obj, jni_str!("onForgetManagedDownload"), jni_sig!("(J)V"), &[JValue::Long(id as i64)])?;
            }
            AppCmd::OpenDownload { path, mime } => {
                let jp = env.new_string(&path)?;
                let jm = env.new_string(&mime)?;
                env.call_method(
                    obj,
                    jni_str!("onOpenDownload"),
                    jni_sig!("(Ljava/lang/String;Ljava/lang/String;)V"),
                    &[JValue::Object(&jp), JValue::Object(&jm)],
                )?;
            }
            AppCmd::ShareText(text) => {
                let jt = env.new_string(&text)?;
                env.call_method(obj, jni_str!("onShareText"), jni_sig!("(Ljava/lang/String;)V"), &[JValue::Object(&jt)])?;
            }
            AppCmd::CopyText(text) => {
                let jt = env.new_string(&text)?;
                env.call_method(obj, jni_str!("onCopyText"), jni_sig!("(Ljava/lang/String;)V"), &[JValue::Object(&jt)])?;
            }
            AppCmd::ClearBrowserData { cache, cookies } => {
                env.call_method(
                    obj,
                    jni_str!("onClearBrowserData"),
                    jni_sig!("(ZZ)V"),
                    &[JValue::Bool(cache), JValue::Bool(cookies)],
                )?;
            }
            AppCmd::CheckForUpdates => {
                env.call_method(obj, jni_str!("onCheckForUpdates"), jni_sig!("()V"), &[])?;
            }
            AppCmd::ShowPromptDialog { kind, title, hint1, val1, hint2, val2 } => {
                let jt = env.new_string(&title)?;
                let jh1 = env.new_string(&hint1)?;
                let jv1 = env.new_string(&val1)?;
                let jh2 = env.new_string(&hint2)?;
                let jv2 = env.new_string(&val2)?;
                env.call_method(
                    obj,
                    jni_str!("onShowPromptDialog"),
                    jni_sig!("(ILjava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)V"),
                    &[
                        JValue::Int(kind),
                        JValue::Object(&jt),
                        JValue::Object(&jh1),
                        JValue::Object(&jv1),
                        JValue::Object(&jh2),
                        JValue::Object(&jv2),
                    ],
                )?;
            }
            AppCmd::TorrentEnsureStarted => {
                env.call_method(obj, jni_str!("onTorrentEnsureStarted"), jni_sig!("()V"), &[])?;
            }
            AppCmd::TorrentAddMagnet(uri) => {
                let ju = env.new_string(&uri)?;
                env.call_method(obj, jni_str!("onTorrentAddMagnet"), jni_sig!("(Ljava/lang/String;)V"), &[JValue::Object(&ju)])?;
            }
            AppCmd::TorrentAddUrl(url) => {
                let ju = env.new_string(&url)?;
                env.call_method(obj, jni_str!("onTorrentAddUrl"), jni_sig!("(Ljava/lang/String;)V"), &[JValue::Object(&ju)])?;
            }
            AppCmd::TorrentPause(id) => {
                env.call_method(obj, jni_str!("onTorrentPause"), jni_sig!("(I)V"), &[JValue::Int(id as i32)])?;
            }
            AppCmd::TorrentResume(id) => {
                env.call_method(obj, jni_str!("onTorrentResume"), jni_sig!("(I)V"), &[JValue::Int(id as i32)])?;
            }
            AppCmd::TorrentRemove { id, delete_files } => {
                env.call_method(
                    obj,
                    jni_str!("onTorrentRemove"),
                    jni_sig!("(IZ)V"),
                    &[JValue::Int(id as i32), JValue::Bool(delete_files)],
                )?;
            }
            AppCmd::YtDlpFetchFormats(page_url) => {
                let ju = env.new_string(&page_url)?;
                env.call_method(obj, jni_str!("onYtDlpFetchFormats"), jni_sig!("(Ljava/lang/String;)V"), &[JValue::Object(&ju)])?;
            }
            AppCmd::YtDlpResolveStream { page_url, title } => {
                let ju = env.new_string(&page_url)?;
                let jt = env.new_string(&title)?;
                env.call_method(
                    obj,
                    jni_str!("onYtDlpResolveStream"),
                    jni_sig!("(Ljava/lang/String;Ljava/lang/String;)V"),
                    &[JValue::Object(&ju), JValue::Object(&jt)],
                )?;
            }
            AppCmd::YtDlpDownload { id, page_url, format_selector, title } => {
                let ju = env.new_string(&page_url)?;
                let jf = env.new_string(&format_selector)?;
                let jt = env.new_string(&title)?;
                env.call_method(
                    obj,
                    jni_str!("onYtDlpDownload"),
                    jni_sig!("(JLjava/lang/String;Ljava/lang/String;Ljava/lang/String;)V"),
                    &[
                        JValue::Long(id as i64),
                        JValue::Object(&ju),
                        JValue::Object(&jf),
                        JValue::Object(&jt),
                    ],
                )?;
            }
            AppCmd::VideoCmd { tab_id, cmd_json } => {
                let jc = env.new_string(&cmd_json)?;
                env.call_method(
                    obj,
                    jni_str!("onVideoCmd"),
                    jni_sig!("(JLjava/lang/String;)V"),
                    &[JValue::Long(tab_id as i64), JValue::Object(&jc)],
                )?;
            }
            AppCmd::PlayerOpen { source_url, page_url, title, start_ms } => {
                let js = env.new_string(&source_url)?;
                let jp = env.new_string(&page_url)?;
                let jt = env.new_string(&title)?;
                env.call_method(
                    obj,
                    jni_str!("onPlayerOpen"),
                    jni_sig!("(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;J)V"),
                    &[JValue::Object(&js), JValue::Object(&jp), JValue::Object(&jt), JValue::Long(start_ms)],
                )?;
            }
            AppCmd::PlayerClose => {
                env.call_method(obj, jni_str!("onPlayerClose"), jni_sig!("()V"), &[])?;
            }
            AppCmd::PlayerTogglePlay => {
                env.call_method(obj, jni_str!("onPlayerTogglePlay"), jni_sig!("()V"), &[])?;
            }
            AppCmd::PlayerReplay => {
                env.call_method(obj, jni_str!("onPlayerReplay"), jni_sig!("()V"), &[])?;
            }
            AppCmd::PlayerSeekTo(ms) => {
                env.call_method(obj, jni_str!("onPlayerSeekTo"), jni_sig!("(J)V"), &[JValue::Long(ms)])?;
            }
            AppCmd::PlayerSetSpeed(sp) => {
                env.call_method(obj, jni_str!("onPlayerSetSpeed"), jni_sig!("(F)V"), &[JValue::Float(sp)])?;
            }
            AppCmd::PlayerSetBrightness(b) => {
                env.call_method(obj, jni_str!("onPlayerSetBrightness"), jni_sig!("(F)V"), &[JValue::Float(b)])?;
            }
            AppCmd::PlayerSetVolume(v) => {
                env.call_method(obj, jni_str!("onPlayerSetVolume"), jni_sig!("(F)V"), &[JValue::Float(v)])?;
            }
            AppCmd::PlayerToggleRotate => {
                env.call_method(obj, jni_str!("onPlayerToggleRotate"), jni_sig!("()V"), &[])?;
            }
            AppCmd::ExitWebFullscreen(tab_id) => {
                env.call_method(obj, jni_str!("onExitWebFullscreen"), jni_sig!("(J)V"), &[JValue::Long(tab_id as i64)])?;
            }
            AppCmd::ExitApp => {
                env.call_method(obj, jni_str!("onExitApp"), jni_sig!("()V"), &[])?;
            }
            AppCmd::SaveStore | AppCmd::UpdateBlockLists => {}
        }
        Ok(())
    });
}

fn jstr(_env: &mut jni::Env<'_>, s: &JString<'_>) -> String {
    if s.is_null() {
        String::new()
    } else {
        s.to_string()
    }
}

// --- JNI Exports (dev.jellyholo.browser.MainActivity) ---

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_jellyholo_browser_MainActivity_nativeInit(
    mut env: EnvUnowned<'_>,
    _cls: JClass<'_>,
    activity: JObject<'_>,
    data_dir: JString<'_>,
    density: jfloat,
    initial_url: JString<'_>,
) {
    let _ = env.with_env(|env| -> jni::errors::Result<()> {
        let vm = env.get_java_vm()?;
        ensure_engine(vm);
        let dir = PathBuf::from(jstr(env, &data_dir));
        let act = env.new_global_ref(&activity)?;
        let u = jstr(env, &initial_url);
        let init_u = if u.trim().is_empty() { None } else { Some(u) };
        send(Msg::Init { data_dir: dir, density, activity: act, initial_url: init_u });
        Ok(())
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_jellyholo_browser_MainActivity_nativeSurfaceReady(
    mut env: EnvUnowned<'_>,
    _cls: JClass<'_>,
    surface: JObject<'_>,
) {
    let _ = env.with_env(|env| -> jni::errors::Result<()> {
        let win = unsafe { ndk_sys::ANativeWindow_fromSurface(env.get_raw() as *mut _, surface.as_raw() as *mut _) };
        if !win.is_null() {
            send(Msg::SurfaceReady(win as usize));
        }
        Ok(())
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_jellyholo_browser_MainActivity_nativeSurfaceDestroyed(
    _env: EnvUnowned<'_>,
    _cls: JClass<'_>,
) {
    send(Msg::SurfaceDestroyed);
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_jellyholo_browser_MainActivity_nativeInsets(
    _env: EnvUnowned<'_>,
    _cls: JClass<'_>,
    top: jint,
    bottom: jint,
) {
    send(Msg::Insets { top: top as f32, bottom: bottom as f32 });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_jellyholo_browser_MainActivity_nativeTouch(
    _env: EnvUnowned<'_>,
    _cls: JClass<'_>,
    kind: jint,
    x: jfloat,
    y: jfloat,
) {
    send(Msg::Touch { kind, x, y });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_jellyholo_browser_MainActivity_nativeBack(
    _env: EnvUnowned<'_>,
    _cls: JClass<'_>,
) {
    send(Msg::Back);
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_jellyholo_browser_MainActivity_nativeNewIntentUrl(
    mut env: EnvUnowned<'_>,
    _cls: JClass<'_>,
    url: JString<'_>,
) {
    let _ = env.with_env(|env| -> jni::errors::Result<()> {
        send(Msg::NewIntentUrl(jstr(env, &url)));
        Ok(())
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_jellyholo_browser_MainActivity_nativeOpenChildTab(
    mut env: EnvUnowned<'_>,
    _cls: JClass<'_>,
    parent_tab_id: jlong,
    url: JString<'_>,
) {
    let _ = env.with_env(|env| -> jni::errors::Result<()> {
        send(Msg::OpenChildTab {
            parent_tab_id: parent_tab_id as u64,
            url: jstr(env, &url),
        });
        Ok(())
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_jellyholo_browser_MainActivity_nativeOpenPopupTab(
    _env: EnvUnowned<'_>,
    _cls: JClass<'_>,
    parent_tab_id: jlong,
    popup_token: jlong,
) {
    send(Msg::OpenPopupTab {
        parent_tab_id: parent_tab_id as u64,
        popup_token: popup_token as u64,
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_jellyholo_browser_MainActivity_nativeCloseTab(
    _env: EnvUnowned<'_>,
    _cls: JClass<'_>,
    tab_id: jlong,
) {
    send(Msg::CloseTabById(tab_id as u64));
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_jellyholo_browser_MainActivity_nativeAppBackground(
    _env: EnvUnowned<'_>,
    _cls: JClass<'_>,
) {
    send(Msg::AppBackground);
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_jellyholo_browser_MainActivity_nativeUrlTextChanged(
    mut env: EnvUnowned<'_>,
    _cls: JClass<'_>,
    text: JString<'_>,
) {
    let _ = env.with_env(|env| -> jni::errors::Result<()> {
        send(Msg::UrlTextChanged(jstr(env, &text)));
        Ok(())
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_jellyholo_browser_MainActivity_nativeUrlSubmitted(
    mut env: EnvUnowned<'_>,
    _cls: JClass<'_>,
    text: JString<'_>,
) {
    let _ = env.with_env(|env| -> jni::errors::Result<()> {
        send(Msg::UrlSubmitted(jstr(env, &text)));
        Ok(())
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_jellyholo_browser_MainActivity_nativeFindTextChanged(
    mut env: EnvUnowned<'_>,
    _cls: JClass<'_>,
    text: JString<'_>,
) {
    let _ = env.with_env(|env| -> jni::errors::Result<()> {
        send(Msg::FindTextChanged(jstr(env, &text)));
        Ok(())
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_jellyholo_browser_MainActivity_nativeFindResults(
    _env: EnvUnowned<'_>,
    _cls: JClass<'_>,
    active: jint,
    total: jint,
) {
    send(Msg::FindResults { active, total });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_jellyholo_browser_MainActivity_nativePageStarted(
    mut env: EnvUnowned<'_>,
    _cls: JClass<'_>,
    tab_id: jlong,
    url: JString<'_>,
) {
    let _ = env.with_env(|env| -> jni::errors::Result<()> {
        send(Msg::PageStarted { tab_id: tab_id as u64, url: jstr(env, &url) });
        Ok(())
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_jellyholo_browser_MainActivity_nativeHistoryUpdated(
    mut env: EnvUnowned<'_>,
    _cls: JClass<'_>,
    tab_id: jlong,
    url: JString<'_>,
    can_back: jboolean,
    can_forward: jboolean,
) {
    let _ = env.with_env(|env| -> jni::errors::Result<()> {
        send(Msg::HistoryUpdated {
            tab_id: tab_id as u64,
            url: jstr(env, &url),
            can_back,
            can_forward,
        });
        Ok(())
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_jellyholo_browser_MainActivity_nativePageProgress(
    _env: EnvUnowned<'_>,
    _cls: JClass<'_>,
    tab_id: jlong,
    progress: jint,
) {
    send(Msg::PageProgress { tab_id: tab_id as u64, progress });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_jellyholo_browser_MainActivity_nativePageTitle(
    mut env: EnvUnowned<'_>,
    _cls: JClass<'_>,
    tab_id: jlong,
    title: JString<'_>,
) {
    let _ = env.with_env(|env| -> jni::errors::Result<()> {
        send(Msg::PageTitle { tab_id: tab_id as u64, title: jstr(env, &title) });
        Ok(())
    });
}

#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub extern "system" fn Java_dev_jellyholo_browser_MainActivity_nativePageFinished(
    mut env: EnvUnowned<'_>,
    _cls: JClass<'_>,
    tab_id: jlong,
    url: JString<'_>,
    title: JString<'_>,
    can_back: jboolean,
    can_forward: jboolean,
    host: JString<'_>,
    is_https: jboolean,
    to_cn: JString<'_>,
    to_o: JString<'_>,
    by_cn: JString<'_>,
    by_o: JString<'_>,
    valid_from: JString<'_>,
    valid_until: JString<'_>,
) {
    let _ = env.with_env(|env| -> jni::errors::Result<()> {
        let ssl = Some(SslInfo {
            host: jstr(env, &host),
            is_https,
            issued_to_cn: jstr(env, &to_cn),
            issued_to_o: jstr(env, &to_o),
            issued_by_cn: jstr(env, &by_cn),
            issued_by_o: jstr(env, &by_o),
            valid_from: jstr(env, &valid_from),
            valid_until: jstr(env, &valid_until),
        });
        send(Msg::PageFinished {
            tab_id: tab_id as u64,
            url: jstr(env, &url),
            title: jstr(env, &title),
            can_back,
            can_forward,
            ssl,
        });
        Ok(())
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_jellyholo_browser_MainActivity_nativeTabThumb(
    mut env: EnvUnowned<'_>,
    _cls: JClass<'_>,
    tab_id: jlong,
    rgba: JByteArray<'_>,
) {
    let _ = env.with_env(|env| -> jni::errors::Result<()> {
        if let Ok(bytes) = env.convert_byte_array(&rgba) {
            send(Msg::TabThumb { tab_id: tab_id as u64, rgba: bytes });
        }
        Ok(())
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_jellyholo_browser_MainActivity_nativeLongPressLink(
    mut env: EnvUnowned<'_>,
    _cls: JClass<'_>,
    url: JString<'_>,
    is_image: jboolean,
) {
    let _ = env.with_env(|env| -> jni::errors::Result<()> {
        send(Msg::LongPressLink { url: jstr(env, &url), is_image });
        Ok(())
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_jellyholo_browser_MainActivity_nativeDownloadRequested(
    mut env: EnvUnowned<'_>,
    _cls: JClass<'_>,
    url: JString<'_>,
    filename: JString<'_>,
    mime: JString<'_>,
    blob_token: jlong,
) {
    let _ = env.with_env(|env| -> jni::errors::Result<()> {
        send(Msg::DownloadRequested {
            url: jstr(env, &url),
            filename: jstr(env, &filename),
            mime: jstr(env, &mime),
            blob_token: blob_token as u64,
        });
        Ok(())
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_jellyholo_browser_MainActivity_nativeDownloadProgress(
    mut env: EnvUnowned<'_>,
    _cls: JClass<'_>,
    id: jlong,
    done: jlong,
    total: jlong,
    path: JString<'_>,
    status_code: jint,
    error: JString<'_>,
) {
    let _ = env.with_env(|env| -> jni::errors::Result<()> {
        let status = match status_code {
            1 => DownloadStatus::Done,
            2 => DownloadStatus::Failed,
            3 => DownloadStatus::Cancelled,
            _ => DownloadStatus::Active,
        };
        let err_s = jstr(env, &error);
        send(Msg::DownloadProgress {
            id: id as u64,
            done: done.max(0) as u64,
            total: total.max(0) as u64,
            path: jstr(env, &path),
            status,
            error: if err_s.is_empty() { None } else { Some(err_s) },
        });
        Ok(())
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_jellyholo_browser_MainActivity_nativePickerSelection(
    mut env: EnvUnowned<'_>,
    _cls: JClass<'_>,
    label: JString<'_>,
) {
    let _ = env.with_env(|env| -> jni::errors::Result<()> {
        send(Msg::PickerSelection(jstr(env, &label)));
        Ok(())
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_jellyholo_browser_MainActivity_nativePickerCommitted(
    mut env: EnvUnowned<'_>,
    _cls: JClass<'_>,
    selector: JString<'_>,
) {
    let _ = env.with_env(|env| -> jni::errors::Result<()> {
        send(Msg::PickerCommitted(jstr(env, &selector)));
        Ok(())
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_jellyholo_browser_MainActivity_nativeShouldBlock(
    mut env: EnvUnowned<'_>,
    _cls: JClass<'_>,
    tab_id: jlong,
    url: JString<'_>,
    page_url: JString<'_>,
    accept: JString<'_>,
) -> jboolean {
    if !ADBLOCK_ON.load(Ordering::Relaxed) {
        return false;
    }
    let mut blocked = false;
    let _ = env.with_env(|env| -> jni::errors::Result<()> {
        let u = jstr(env, &url);
        let p = jstr(env, &page_url);
        let a = jstr(env, &accept);
        blocked = jellyblock::BLOCKER.should_block(&u, &p, &a);
        Ok(())
    });
    if blocked {
        send(Msg::AdBlocked(tab_id as u64));
        true
    } else {
        false
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_jellyholo_browser_MainActivity_nativeShouldBlockPage(
    mut env: EnvUnowned<'_>,
    _cls: JClass<'_>,
    tab_id: jlong,
    url: JString<'_>,
    from_url: JString<'_>,
) -> jboolean {
    if !ADBLOCK_ON.load(Ordering::Relaxed) || !POPUPS_ON.load(Ordering::Relaxed) {
        return false;
    }
    let mut blocked = false;
    let _ = env.with_env(|env| -> jni::errors::Result<()> {
        let u = jstr(env, &url);
        let f = jstr(env, &from_url);
        blocked = jellyblock::BLOCKER.should_block_page(&u, &f);
        Ok(())
    });
    if blocked {
        send(Msg::AdBlocked(tab_id as u64));
        true
    } else {
        false
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_jellyholo_browser_MainActivity_nativeHideCss(
    mut env: EnvUnowned<'_>,
    _cls: JClass<'_>,
    url: JString<'_>,
) -> jstring {
    let mut out = std::ptr::null_mut();
    let _ = env.with_env(|env| -> jni::errors::Result<()> {
        let css = if ADBLOCK_ON.load(Ordering::Relaxed) {
            jellyblock::ELEMENT_RULES.hide_css(&jstr(env, &url))
        } else {
            String::new()
        };
        let js = env.new_string(&css)?;
        out = js.into_raw();
        Ok(())
    });
    out
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_jellyholo_browser_MainActivity_nativeCompileBlockLists(
    mut env: EnvUnowned<'_>,
    _cls: JClass<'_>,
    ids: JObjectArray<'_, JString<'_>>,
    bodies: JObjectArray<'_, JString<'_>>,
    errors: JObjectArray<'_, JString<'_>>,
) {
    let _ = env.with_env(|env| -> jni::errors::Result<()> {
        let n = ids.len(env)?;
        let mut results = Vec::with_capacity(n);
        let mut valid_texts: Vec<String> = Vec::new();
        for i in 0..n {
            let id_s = ids.get_element(env, i)?;
            let body_s = bodies.get_element(env, i)?;
            let err_s = errors.get_element(env, i)?;
            let id = jstr(env, &id_s);
            let body = jstr(env, &body_s);
            let err = jstr(env, &err_s);
            if !err.is_empty() {
                results.push((id, None, None, Some(err)));
            } else if looks_like_filter_list(&body) {
                let title = parse_list_title(&body);
                let exp = parse_list_expiry_ms(&body);
                valid_texts.push(body);
                results.push((id, title, Some(exp), None));
            } else {
                results.push((id, None, None, Some("Not a filter list".into())));
            }
        }
        let compiled = if !valid_texts.is_empty() {
            let refs: Vec<&str> = valid_texts.iter().map(|s| s.as_str()).collect();
            let bytes = jellyblock::compile(&refs);
            let ok = jellyblock::BLOCKER.load(&bytes);
            if ok {
                let dir = data_dir_get();
                let _ = save_atomic(&dir.join("adblock_engine.dat"), &bytes);
            }
            ok
        } else {
            false
        };
        send(Msg::BlockListsUpdated { results, compiled });
        Ok(())
    });
}

fn save_atomic(dst: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = dst.with_extension("dat.tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, dst)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_jellyholo_browser_MainActivity_nativeSuggestionsLoaded(
    mut env: EnvUnowned<'_>,
    _cls: JClass<'_>,
    query: JString<'_>,
    body: JString<'_>,
) {
    let _ = env.with_env(|env| -> jni::errors::Result<()> {
        send(Msg::SuggestionsLoaded { query: jstr(env, &query), body: jstr(env, &body) });
        Ok(())
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_jellyholo_browser_MainActivity_nativeToast(
    mut env: EnvUnowned<'_>,
    _cls: JClass<'_>,
    msg: JString<'_>,
) {
    let _ = env.with_env(|env| -> jni::errors::Result<()> {
        send(Msg::Toast(jstr(env, &msg)));
        Ok(())
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_jellyholo_browser_MainActivity_nativeDialogResult(
    mut env: EnvUnowned<'_>,
    _cls: JClass<'_>,
    kind: jint,
    a: JString<'_>,
    b: JString<'_>,
) {
    let _ = env.with_env(|env| -> jni::errors::Result<()> {
        send(Msg::DialogResult { kind, a: jstr(env, &a), b: jstr(env, &b) });
        Ok(())
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_jellyholo_browser_MainActivity_nativeTorrentStats(
    mut env: EnvUnowned<'_>,
    _cls: JClass<'_>,
    json: JString<'_>,
) {
    let _ = env.with_env(|env| -> jni::errors::Result<()> {
        send(Msg::TorrentStats(jstr(env, &json)));
        Ok(())
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_jellyholo_browser_MainActivity_nativeVideoFormats(
    mut env: EnvUnowned<'_>,
    _cls: JClass<'_>,
    page_url: JString<'_>,
    title: JString<'_>,
    formats_json: JString<'_>,
    error: JString<'_>,
) {
    let _ = env.with_env(|env| -> jni::errors::Result<()> {
        send(Msg::VideoFormats {
            page_url: jstr(env, &page_url),
            title: jstr(env, &title),
            formats_json: jstr(env, &formats_json),
            error: jstr(env, &error),
        });
        Ok(())
    });
}

#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub extern "system" fn Java_dev_jellyholo_browser_MainActivity_nativeVideoState(
    mut env: EnvUnowned<'_>,
    _cls: JClass<'_>,
    tab_id: jlong,
    playing: jboolean,
    time_sec: jfloat,
    dur_sec: jfloat,
    rate: jfloat,
    title: JString<'_>,
    page_url: JString<'_>,
    src_url: JString<'_>,
    fullscreen: jboolean,
) {
    let _ = env.with_env(|env| -> jni::errors::Result<()> {
        send(Msg::VideoStateUpdate(VideoState {
            tab_id: tab_id as u64,
            playing,
            time: time_sec as f64,
            duration: dur_sec as f64,
            rate,
            title: jstr(env, &title),
            page_url: jstr(env, &page_url),
            src_url: jstr(env, &src_url),
            fullscreen,
        }));
        Ok(())
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_jellyholo_browser_MainActivity_nativeVideoFrameAvailable(
    _env: EnvUnowned<'_>,
    _cls: JClass<'_>,
) {
    send(Msg::VideoFrameAvailable);
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_jellyholo_browser_MainActivity_nativePlayerStatus(
    mut env: EnvUnowned<'_>,
    _cls: JClass<'_>,
    playing: jboolean,
    pos_ms: jlong,
    dur_ms: jlong,
    vw: jint,
    vh: jint,
    error: JString<'_>,
) {
    let _ = env.with_env(|env| -> jni::errors::Result<()> {
        send(Msg::PlayerStatus {
            playing,
            pos_ms,
            dur_ms,
            vw: vw.max(0) as u32,
            vh: vh.max(0) as u32,
            error: jstr(env, &error),
        });
        Ok(())
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_jellyholo_browser_MainActivity_nativeYtDlpStreamResolved(
    mut env: EnvUnowned<'_>,
    _cls: JClass<'_>,
    page_url: JString<'_>,
    title: JString<'_>,
    stream_url: JString<'_>,
    error: JString<'_>,
) {
    let _ = env.with_env(|env| -> jni::errors::Result<()> {
        send(Msg::YtDlpStreamResolved {
            page_url: jstr(env, &page_url),
            title: jstr(env, &title),
            stream_url: jstr(env, &stream_url),
            error: jstr(env, &error),
        });
        Ok(())
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_jellyholo_browser_MainActivity_nativeSniffedStream(
    mut env: EnvUnowned<'_>,
    _cls: JClass<'_>,
    tab_id: jlong,
    url: JString<'_>,
) {
    let _ = env.with_env(|env| -> jni::errors::Result<()> {
        send(Msg::SniffedStream { tab_id: tab_id as u64, url: jstr(env, &url) });
        Ok(())
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_jellyholo_browser_MainActivity_nativePlayerCompleted(
    _env: EnvUnowned<'_>,
    _cls: JClass<'_>,
) {
    send(Msg::PlayerCompleted);
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_jellyholo_browser_MainActivity_nativeUpdateStatus(
    mut env: EnvUnowned<'_>,
    _cls: JClass<'_>,
    status: JString<'_>,
    toast: JString<'_>,
) {
    let _ = env.with_env(|env| -> jni::errors::Result<()> {
        send(Msg::UpdateStatus {
            status: jstr(env, &status),
            toast: jstr(env, &toast),
        });
        Ok(())
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_jellyholo_browser_MainActivity_nativeTryTakeoverFullscreen(
    _env: EnvUnowned<'_>,
    _cls: JClass<'_>,
    tab_id: jlong,
) {
    send(Msg::TryTakeoverFullscreen(tab_id as u64));
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_jellyholo_browser_MainActivity_nativeWebFullscreenEntered(
    mut env: EnvUnowned<'_>,
    _cls: JClass<'_>,
    tab_id: jlong,
    title: JString<'_>,
    brightness: jfloat,
    volume: jfloat,
) {
    let _ = env.with_env(|env| -> jni::errors::Result<()> {
        send(Msg::WebFullscreenEntered {
            tab_id: tab_id as u64,
            title: jstr(env, &title),
            brightness,
            volume,
        });
        Ok(())
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_jellyholo_browser_MainActivity_nativeWebFullscreenExited(
    _env: EnvUnowned<'_>,
    _cls: JClass<'_>,
) {
    send(Msg::WebFullscreenExited);
}
