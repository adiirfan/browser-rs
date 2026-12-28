//! Video downloads with yt-dlp. It lives in its own framework (see ios/ytdlp), which is only
//! loaded when a video is first asked for, so the browser starts as fast without it.

use std::collections::HashMap;
use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_void};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use browser_core::ui::VideoFormat;
use serde_json::{json, Value};

pub enum Event {
    Formats { page: String, title: String, formats: Vec<VideoFormat>, error: Option<String> },
    Stream { page: String, title: String, url: String, error: String },
    Progress { id: u64, done: u64, total: u64 },
    Done { id: u64, size: u64, path: String },
    Failed { id: u64, error: String },
    Toast(String),
    /// A download is over, however it went
    Ended,
}

#[repr(C)]
struct Host {
    event: extern "C" fn(*const c_char),
    repack: extern "C" fn(*const *const c_char, usize, *const c_char) -> *mut c_char,
}

type JobFn = unsafe extern "C" fn(*const Host, *const c_char, *const c_char, *const c_char);

unsafe extern "C" {
    fn hb_host_page_context(token: u64, page_url: *const c_char);
}

static HOST: Host = Host { event: on_event, repack: on_repack };
static SINK: OnceLock<fn(Event)> = OnceLock::new();
static DIRS: OnceLock<(PathBuf, PathBuf)> = OnceLock::new();
static NEXT_TOKEN: AtomicU64 = AtomicU64::new(1);
/// Jobs waiting for the page's cookies and video link
static WAITING: Mutex<Option<HashMap<u64, Value>>> = Mutex::new(None);
/// Downloads under way
static RUNNING: Mutex<Vec<u64>> = Mutex::new(Vec::new());

pub fn init(bundle: &Path, work: PathBuf, sink: fn(Event)) {
    let _ = DIRS.set((bundle.to_path_buf(), work));
    let _ = SINK.set(sink);
}

pub fn is_downloading() -> bool {
    !RUNNING.lock().unwrap().is_empty()
}

pub fn formats(page: &str, title: &str, links: &[String]) {
    run(json!({ "kind": "formats", "page": page, "title": title }), links);
}

pub fn stream(page: &str, title: &str, links: &[String]) {
    run(json!({ "kind": "stream", "page": page, "title": title }), links);
}

pub fn download(id: u64, page: &str, choice: &str, title: &str, folder: &Path, links: &[String]) {
    RUNNING.lock().unwrap().push(id);
    let folder = folder.to_string_lossy();
    run(
        json!({ "kind": "download", "id": id, "page": page, "choice": choice, "title": title, "folder": folder }),
        links,
    );
}

pub fn cancel(id: u64) {
    if RUNNING.lock().unwrap().contains(&id) {
        send(&json!({ "kind": "cancel", "id": id }));
    }
}

/// Asks the open page for its cookies and video link first; `on_page_context` carries on.
fn run(mut job: Value, links: &[String]) {
    let page = CString::new(job["page"].as_str().unwrap_or("").replace('\0', "")).unwrap_or_default();
    job["direct"] = links.into();
    let token = NEXT_TOKEN.fetch_add(1, Ordering::Relaxed);
    WAITING.lock().unwrap().get_or_insert_default().insert(token, job);
    unsafe { hb_host_page_context(token, page.as_ptr()) };
}

pub fn on_page_context(token: u64, context: &str) {
    let Some(mut job) = WAITING.lock().unwrap().as_mut().and_then(|w| w.remove(&token)) else {
        return;
    };
    let ctx: Value = serde_json::from_str(context).unwrap_or_default();
    job["cookies"] = ctx["cookies"].clone();
    job["ua"] = ctx["ua"].clone();
    if job["title"].as_str().is_none_or(|t| t.trim().is_empty()) {
        job["title"] = ctx["title"].clone();
    }
    // The page's own answer is about the video on screen, so it goes before links seen earlier
    let mut links: Vec<Value> = Vec::new();
    for l in ctx["links"].as_array().into_iter().chain(job["direct"].as_array()).flatten() {
        if l.as_str().is_some_and(|u| u.starts_with("http")) && !links.contains(l) && links.len() < 5 {
            links.push(l.clone());
        }
    }
    job["direct"] = links.into();
    send(&job);
}

fn job_fn() -> Option<JobFn> {
    static F: OnceLock<Option<JobFn>> = OnceLock::new();
    *F.get_or_init(|| {
        let (bundle, _) = DIRS.get()?;
        let lib = bundle.join("Frameworks/HoloYtDlp.framework/HoloYtDlp");
        let path = CString::new(lib.to_string_lossy().as_bytes()).ok()?;
        unsafe {
            let handle = libc::dlopen(path.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL);
            if handle.is_null() {
                let why = libc::dlerror();
                if !why.is_null() {
                    log::warn!("yt-dlp didn't load: {}", CStr::from_ptr(why).to_string_lossy());
                }
                return None;
            }
            let f = libc::dlsym(handle, c"holo_ytdlp_job".as_ptr());
            (!f.is_null()).then(|| std::mem::transmute::<*mut c_void, JobFn>(f))
        }
    })
}

fn send(job: &Value) {
    let (Some(f), Some((bundle, work))) = (job_fn(), DIRS.get()) else {
        fail(job, "Video downloads are missing from this copy of the app");
        return;
    };
    let c = |s: &str| CString::new(s.replace('\0', "")).unwrap_or_default();
    let (b, w, j) = (c(&bundle.to_string_lossy()), c(&work.to_string_lossy()), c(&job.to_string()));
    unsafe { f(&HOST, b.as_ptr(), w.as_ptr(), j.as_ptr()) };
}

fn emit(ev: Event) {
    if let Some(sink) = SINK.get() {
        sink(ev);
    }
}

fn fail(job: &Value, why: &str) {
    let page = job["page"].as_str().unwrap_or("").to_string();
    match job["kind"].as_str() {
        Some("formats") => {
            emit(Event::Formats { page, title: "Video".into(), formats: Vec::new(), error: Some(why.into()) });
        }
        Some("stream") => emit(Event::Stream { page, title: String::new(), url: String::new(), error: why.into() }),
        Some("download") => {
            let id = job["id"].as_u64().unwrap_or(0);
            ended(id);
            emit(Event::Failed { id, error: why.into() });
        }
        _ => {}
    }
}

fn ended(id: u64) {
    RUNNING.lock().unwrap().retain(|x| *x != id);
    emit(Event::Ended);
}

extern "C" fn on_event(json: *const c_char) {
    if json.is_null() {
        return;
    }
    let text = unsafe { CStr::from_ptr(json) }.to_string_lossy();
    let Ok(v) = serde_json::from_str::<Value>(&text) else { return };
    let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
    let n = |k: &str| v[k].as_u64().unwrap_or(0);
    match v["type"].as_str().unwrap_or("") {
        "formats" => emit(Event::Formats {
            page: s("page"),
            title: s("title"),
            formats: serde_json::from_value(v["formats"].clone()).unwrap_or_default(),
            error: Some(s("error")).filter(|e| !e.is_empty()),
        }),
        "stream" => emit(Event::Stream { page: s("page"), title: s("title"), url: s("url"), error: s("error") }),
        "progress" => emit(Event::Progress { id: n("id"), done: n("done"), total: n("total") }),
        "done" => emit(Event::Done { id: n("id"), size: n("size"), path: format!("dl://{}", s("name")) }),
        "failed" => emit(Event::Failed { id: n("id"), error: s("error") }),
        "toast" => emit(Event::Toast(s("text"))),
        "ended" => ended(n("id")),
        "broken" => {
            // Python itself didn't start, so nothing that was asked for will be answered
            for id in std::mem::take(&mut *RUNNING.lock().unwrap()) {
                emit(Event::Failed { id, error: "The video downloader didn't start".into() });
            }
            emit(Event::Ended);
            emit(Event::Toast("The video downloader didn't start".into()));
        }
        _ => {}
    }
}

extern "C" fn on_repack(inputs: *const *const c_char, count: usize, out: *const c_char) -> *mut c_char {
    let path = |p: *const c_char| PathBuf::from(unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned());
    let result = std::panic::catch_unwind(|| {
        let files: Vec<PathBuf> = (0..count).map(|i| path(unsafe { *inputs.add(i) })).collect();
        let refs: Vec<&Path> = files.iter().map(PathBuf::as_path).collect();
        browser_core::ts_mp4::remux(&refs, &path(out))
    });
    let err = match result {
        Ok(Ok(())) => return std::ptr::null_mut(),
        Ok(Err(e)) => e,
        Err(_) => "couldn't repack this video".into(),
    };
    let c = CString::new(err).unwrap_or_default();
    // Freed by the caller with free()
    unsafe { libc::strdup(c.as_ptr()) }
}
