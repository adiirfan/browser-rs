//! Dedicated high-priority native `AChoreographer` vsync driver on Android.
//!
//! Wakes the render thread directly from SurfaceFlinger's DisplayEventReceiver
//! at the display's full refresh rate (e.g. 120 Hz) with zero Java/JNI roundtrips.

#![cfg(target_os = "android")]

use std::ffi::{c_long, c_void};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread;

use ndk_sys as sys;

type PostFrame64 = unsafe extern "C" fn(
    *mut sys::AChoreographer,
    Option<unsafe extern "C" fn(i64, *mut c_void)>,
    *mut c_void,
);

struct NativeState {
    looper: AtomicUsize,
    arm_req: AtomicBool,
    posted: AtomicBool,
    want: &'static AtomicBool,
    on_tick: fn(i64),
}

static STATE: OnceLock<NativeState> = OnceLock::new();
static POST64: OnceLock<Option<PostFrame64>> = OnceLock::new();
static CHOREO: AtomicUsize = AtomicUsize::new(0);

#[cfg(target_pointer_width = "32")]
fn mono_ns() -> i64 {
    let mut ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts) };
    ts.tv_sec as i64 * 1_000_000_000 + ts.tv_nsec as i64
}

fn load_post64() -> Option<PostFrame64> {
    *POST64.get_or_init(|| unsafe {
        let lib = libc::dlopen(c"libandroid.so".as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL);
        if lib.is_null() {
            return None;
        }
        let sym = libc::dlsym(lib, c"AChoreographer_postFrameCallback64".as_ptr());
        (!sym.is_null()).then(|| std::mem::transmute::<*mut c_void, PostFrame64>(sym))
    })
}

fn post_callback(choreo: *mut sys::AChoreographer) {
    if let Some(f64) = load_post64() {
        unsafe { f64(choreo, Some(on_vsync_64), std::ptr::null_mut()) };
    } else {
        unsafe { sys::AChoreographer_postFrameCallback(choreo, Some(on_vsync_32), std::ptr::null_mut()) };
    }
}

fn handle_vsync(ns: i64) {
    let Some(st) = STATE.get() else { return };
    st.posted.store(false, Ordering::Release);
    (st.on_tick)(ns);
    if st.want.load(Ordering::Acquire) && !st.posted.swap(true, Ordering::AcqRel) {
        let choreo = CHOREO.load(Ordering::Acquire) as *mut sys::AChoreographer;
        if !choreo.is_null() {
            post_callback(choreo);
        } else {
            st.posted.store(false, Ordering::Release);
        }
    }
}

unsafe extern "C" fn on_vsync_64(frame_time_nanos: i64, _data: *mut c_void) {
    handle_vsync(frame_time_nanos);
}

unsafe extern "C" fn on_vsync_32(frame_time_nanos: c_long, _data: *mut c_void) {
    #[cfg(target_pointer_width = "64")]
    let ns = frame_time_nanos as i64;
    #[cfg(target_pointer_width = "32")]
    let ns = {
        let now = mono_ns();
        let delta = (frame_time_nanos as i32).wrapping_sub(now as i32) as i64;
        now + delta
    };
    handle_vsync(ns);
}

/// Starts the dedicated urgent-display `ALooper` + `AChoreographer` thread once.
/// Returns `true` when native vsync is active and ready.
pub fn start(want: &'static AtomicBool, on_tick: fn(i64)) -> bool {
    if let Some(st) = STATE.get() {
        return st.looper.load(Ordering::Acquire) != 0;
    }
    let _ = STATE.set(NativeState {
        looper: AtomicUsize::new(0),
        arm_req: AtomicBool::new(false),
        posted: AtomicBool::new(false),
        want,
        on_tick,
    });
    let ready = Arc::new((Mutex::new(None::<bool>), Condvar::new()));
    let ready_c = Arc::clone(&ready);
    if thread::Builder::new()
        .name("holo-vsync".into())
        .spawn(move || {
            unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, -8) };
            let looper = unsafe {
                sys::ALooper_prepare(sys::ALOOPER_PREPARE_ALLOW_NON_CALLBACKS as i32)
            };
            let choreo = if looper.is_null() {
                std::ptr::null_mut()
            } else {
                unsafe { sys::AChoreographer_getInstance() }
            };
            let ok = !looper.is_null() && !choreo.is_null();
            if ok {
                CHOREO.store(choreo as usize, Ordering::Release);
                if let Some(st) = STATE.get() {
                    st.looper.store(looper as usize, Ordering::Release);
                }
                log::info!("vsync: native AChoreographer ready (post64={})", load_post64().is_some());
            } else {
                log::warn!("vsync: native AChoreographer unavailable");
            }
            {
                let (lock, cvar) = &*ready_c;
                *lock.lock().unwrap() = Some(ok);
                cvar.notify_all();
            }
            if !ok {
                return;
            }
            let st = STATE.get().expect("state initialized");
            loop {
                if st.arm_req.swap(false, Ordering::AcqRel) && !st.posted.swap(true, Ordering::AcqRel) {
                    post_callback(choreo);
                }
                unsafe {
                    sys::ALooper_pollOnce(
                        -1,
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                    );
                }
            }
        })
        .is_err()
    {
        return false;
    }
    let (lock, cvar) = &*ready;
    let mut guard = lock.lock().unwrap();
    while guard.is_none() {
        guard = cvar.wait(guard).unwrap();
    }
    guard.unwrap_or(false)
}

/// Requests the next vsync callback on the native `AChoreographer` thread (lock-free, zero JNI).
pub fn request() -> bool {
    let Some(st) = STATE.get() else { return false };
    let looper = st.looper.load(Ordering::Acquire) as *mut sys::ALooper;
    if looper.is_null() {
        return false;
    }
    if st.posted.load(Ordering::Acquire) {
        return true;
    }
    st.arm_req.store(true, Ordering::Release);
    unsafe { sys::ALooper_wake(looper) };
    true
}
