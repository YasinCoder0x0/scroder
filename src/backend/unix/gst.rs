//! A minimal GStreamer pipeline runner, loaded at run time.
//!
//! Wayland capture streams the PipeWire node through GStreamer. Desktops that
//! offer screen sharing already ship the GStreamer libraries and the
//! `pipewiresrc` plugin, but usually not the separate command line tools
//! (`gst-launch-1.0`). Scroder therefore re-runs itself as a tiny pipeline host
//! (`scroder --gst-run <pipeline>`), linking GStreamer with `dlopen` so the
//! binary has no build-time or package dependency on it.

use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};

/// Hidden command line switch: run a pipeline description until EOS.
pub const RUN_ARG: &str = "--gst-run";
/// Hidden command line switch: exit 0 when every named element exists.
pub const PROBE_ARG: &str = "--gst-probe";

const LIBRARY: &[u8] = b"libgstreamer-1.0.so.0\0";

const STATE_NULL: c_int = 1;
const STATE_PLAYING: c_int = 4;
const STATE_CHANGE_FAILURE: c_int = 0;
const MESSAGE_EOS: c_uint = 1 << 0;
const MESSAGE_ERROR: c_uint = 1 << 1;
const POLL_NS: u64 = 50_000_000;

#[repr(C)]
struct GError {
    domain: u32,
    code: c_int,
    message: *const c_char,
}

type Ptr = *mut c_void;

struct Api {
    init: unsafe extern "C" fn(*mut c_int, *mut *mut *mut c_char),
    parse_launch: unsafe extern "C" fn(*const c_char, *mut *mut GError) -> Ptr,
    set_state: unsafe extern "C" fn(Ptr, c_int) -> c_int,
    get_bus: unsafe extern "C" fn(Ptr) -> Ptr,
    pop_filtered: unsafe extern "C" fn(Ptr, u64, c_uint) -> Ptr,
    parse_error: unsafe extern "C" fn(Ptr, *mut *mut GError, *mut *mut c_char),
    get_structure: unsafe extern "C" fn(Ptr) -> Ptr,
    send_event: unsafe extern "C" fn(Ptr, Ptr) -> c_int,
    new_eos: unsafe extern "C" fn() -> Ptr,
    factory_find: unsafe extern "C" fn(*const c_char) -> Ptr,
    mini_object_unref: unsafe extern "C" fn(Ptr),
    object_unref: unsafe extern "C" fn(Ptr),
    error_free: unsafe extern "C" fn(*mut GError),
    free: unsafe extern "C" fn(Ptr),
}

unsafe fn symbol<T: Copy>(handle: Ptr, name: &str) -> Result<T> {
    let cname = CString::new(name).expect("symbol names have no NUL");
    let ptr = libc::dlsym(handle, cname.as_ptr());
    if ptr.is_null() {
        return Err(anyhow!("GStreamer is missing the symbol {name}"));
    }
    debug_assert_eq!(std::mem::size_of::<T>(), std::mem::size_of::<Ptr>());
    Ok(std::mem::transmute_copy(&ptr))
}

impl Api {
    fn load() -> Result<Self> {
        unsafe {
            let handle = libc::dlopen(LIBRARY.as_ptr().cast(), libc::RTLD_NOW | libc::RTLD_LOCAL);
            if handle.is_null() {
                return Err(anyhow!(
                    "the GStreamer library (libgstreamer-1.0) is not installed"
                ));
            }
            // dlsym on a handle also searches the library's dependencies, so
            // the GLib helpers resolve through the same handle.
            Ok(Self {
                init: symbol(handle, "gst_init")?,
                parse_launch: symbol(handle, "gst_parse_launch")?,
                set_state: symbol(handle, "gst_element_set_state")?,
                get_bus: symbol(handle, "gst_element_get_bus")?,
                pop_filtered: symbol(handle, "gst_bus_timed_pop_filtered")?,
                parse_error: symbol(handle, "gst_message_parse_error")?,
                get_structure: symbol(handle, "gst_message_get_structure")?,
                send_event: symbol(handle, "gst_element_send_event")?,
                new_eos: symbol(handle, "gst_event_new_eos")?,
                factory_find: symbol(handle, "gst_element_factory_find")?,
                mini_object_unref: symbol(handle, "gst_mini_object_unref")?,
                object_unref: symbol(handle, "gst_object_unref")?,
                error_free: symbol(handle, "g_error_free")?,
                free: symbol(handle, "g_free")?,
            })
        }
    }

    unsafe fn take_error(&self, error: *mut GError) -> String {
        if error.is_null() {
            return "unknown GStreamer error".into();
        }
        let text = if (*error).message.is_null() {
            "unknown GStreamer error".to_string()
        } else {
            CStr::from_ptr((*error).message)
                .to_string_lossy()
                .into_owned()
        };
        (self.error_free)(error);
        text
    }
}

static STOP: AtomicBool = AtomicBool::new(false);

extern "C" fn request_stop(_signal: c_int) {
    STOP.store(true, Ordering::SeqCst);
}

/// Runs `description` (gst-launch syntax) until end of stream. SIGINT or
/// SIGTERM sends EOS first so muxers and encoders downstream can finish, the
/// same as `gst-launch-1.0 -e`. Returns the process exit code.
pub fn run(description: &str) -> i32 {
    let api = match Api::load() {
        Ok(api) => api,
        Err(err) => {
            eprintln!("error: {err}");
            return 2;
        }
    };
    let Ok(description) = CString::new(description) else {
        eprintln!("error: invalid pipeline description");
        return 2;
    };
    unsafe {
        let handler = request_stop as extern "C" fn(c_int) as libc::sighandler_t;
        libc::signal(libc::SIGINT, handler);
        libc::signal(libc::SIGTERM, handler);

        (api.init)(null_mut(), null_mut());
        let mut error: *mut GError = null_mut();
        let pipeline = (api.parse_launch)(description.as_ptr(), &mut error);
        if !error.is_null() {
            eprintln!("error: {}", api.take_error(error));
            if !pipeline.is_null() {
                (api.object_unref)(pipeline);
            }
            return 1;
        }
        if pipeline.is_null() {
            eprintln!("error: the pipeline could not be created");
            return 1;
        }
        if (api.set_state)(pipeline, STATE_PLAYING) == STATE_CHANGE_FAILURE {
            eprintln!("error: the pipeline could not start");
            (api.set_state)(pipeline, STATE_NULL);
            (api.object_unref)(pipeline);
            return 1;
        }

        let bus = (api.get_bus)(pipeline);
        let mut code = 0;
        let mut eos_sent: Option<Instant> = None;
        loop {
            // Popping discards messages outside the mask, so wait for both
            // kinds at once. EOS messages carry no structure; errors do.
            let message = (api.pop_filtered)(bus, POLL_NS, MESSAGE_ERROR | MESSAGE_EOS);
            if !message.is_null() {
                if (api.get_structure)(message).is_null() {
                    (api.mini_object_unref)(message);
                    break;
                }
                let mut error: *mut GError = null_mut();
                let mut debug: *mut c_char = null_mut();
                (api.parse_error)(message, &mut error, &mut debug);
                eprintln!("error: {}", api.take_error(error));
                if !debug.is_null() {
                    (api.free)(debug.cast());
                }
                (api.mini_object_unref)(message);
                code = 1;
                break;
            }
            if STOP.load(Ordering::SeqCst) {
                match eos_sent {
                    None => {
                        (api.send_event)(pipeline, (api.new_eos)());
                        eos_sent = Some(Instant::now());
                    }
                    Some(sent) if sent.elapsed() > Duration::from_secs(3) => break,
                    Some(_) => {}
                }
            }
        }
        (api.set_state)(pipeline, STATE_NULL);
        (api.object_unref)(bus);
        (api.object_unref)(pipeline);
        code
    }
}

/// Exit code 0 when GStreamer loads and every element in `names` exists.
pub fn probe(names: &[String]) -> i32 {
    let api = match Api::load() {
        Ok(api) => api,
        Err(err) => {
            eprintln!("error: {err}");
            return 2;
        }
    };
    unsafe {
        (api.init)(null_mut(), null_mut());
        let mut code = 0;
        for name in names {
            let Ok(cname) = CString::new(name.as_str()) else {
                return 2;
            };
            let factory = (api.factory_find)(cname.as_ptr());
            if factory.is_null() {
                eprintln!("missing GStreamer element: {name}");
                code = 1;
            } else {
                (api.object_unref)(factory);
            }
        }
        code
    }
}

/// Handles the hidden `--gst-run` / `--gst-probe` switches. Returns the exit
/// code when the process was started as a pipeline host.
pub fn dispatch(args: &[String]) -> Option<i32> {
    match args.first().map(String::as_str) {
        Some(RUN_ARG) => Some(match args.get(1) {
            Some(description) => run(description),
            None => 2,
        }),
        Some(PROBE_ARG) => Some(probe(&args[1..])),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Needs the GStreamer core libraries (present on most Linux desktops).
    #[test]
    #[ignore = "needs GStreamer"]
    fn runs_a_test_pipeline_to_eos() {
        assert_eq!(probe(&["fakesrc".into(), "fakesink".into()]), 0);
        assert_ne!(probe(&["no-such-element-scroder".into()]), 0);
        assert_eq!(run("fakesrc num-buffers=5 ! fakesink"), 0);
        assert_ne!(run("no-such-element-scroder ! fakesink"), 0);
    }
}
