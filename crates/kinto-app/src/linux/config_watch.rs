//! Pure-Rust Linux `inotify` config watcher (200 ms debounce, zero extra crates).

use std::ffi::{CStr, CString};
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::config_common::load_config_with_retry;
use crate::logging;
use crate::runtime::{AppRuntime, RuntimeSignal};

const DEBOUNCE_WINDOW: Duration = Duration::from_millis(200);

pub struct ConfigWatcher {
    stop_flag: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl ConfigWatcher {
    pub fn start(runtime: Arc<AppRuntime>, stop_flag: Arc<AtomicBool>) -> Result<Self, String> {
        let config_path = runtime.config_path.clone();
        let watch_dir = match config_path.parent() {
            Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
            _ => std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
        };
        let target_name = config_path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .ok_or_else(|| format!("config path '{}' has no filename", config_path.display()))?;

        let stop_t = Arc::clone(&stop_flag);
        let thread = thread::Builder::new()
            .name("kinto-watch-linux".to_string())
            .spawn(move || watch_loop(runtime, watch_dir, target_name, stop_t))
            .map_err(|e| format!("failed to spawn config watcher thread: {e}"))?;

        Ok(Self {
            stop_flag,
            thread: Some(thread),
        })
    }

    pub fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::Release);
        if let Some(join) = self.thread.take() {
            let _ = join.join();
        }
    }
}

impl Drop for ConfigWatcher {
    fn drop(&mut self) {
        self.stop();
    }
}

fn watch_loop(
    runtime: Arc<AppRuntime>,
    watch_dir: PathBuf,
    target_name: String,
    stop_flag: Arc<AtomicBool>,
) {
    let fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
    if fd < 0 {
        logging::warn("inotify_init1 failed; config hot-reload disabled");
        return;
    }

    let Ok(dir_c) = CString::new(watch_dir.as_os_str().as_bytes()) else {
        unsafe { libc::close(fd) };
        return;
    };
    let mask = libc::IN_CLOSE_WRITE | libc::IN_MOVED_TO | libc::IN_CREATE;
    let wd = unsafe { libc::inotify_add_watch(fd, dir_c.as_ptr(), mask) };
    if wd < 0 {
        logging::warn(&format!(
            "inotify_add_watch failed for '{}'; config hot-reload disabled",
            watch_dir.display()
        ));
        unsafe { libc::close(fd) };
        return;
    }

    let mut buf = [0u8; 4096];
    let mut deadline: Option<Instant> = None;

    while !stop_flag.load(Ordering::Acquire) {
        let mut pfd = libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        let timeout_ms = match deadline {
            Some(dl) => dl
                .saturating_duration_since(Instant::now())
                .as_millis()
                .min(200) as i32,
            None => 250,
        };
        let rc = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
        if rc > 0 && (pfd.revents & libc::POLLIN) != 0 {
            let n = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
            if n > 0 && events_match(&buf[..n as usize], &target_name) {
                deadline = Some(Instant::now() + DEBOUNCE_WINDOW);
            }
        }
        if let Some(dl) = deadline {
            if Instant::now() >= dl {
                deadline = None;
                apply_reload(&runtime);
            }
        }
    }

    unsafe {
        libc::inotify_rm_watch(fd, wd);
        libc::close(fd);
    }
}

fn events_match(bytes: &[u8], target_name: &str) -> bool {
    let hdr_size = std::mem::size_of::<libc::inotify_event>();
    let mut offset = 0usize;
    while offset + hdr_size <= bytes.len() {
        let ev = unsafe { &*(bytes.as_ptr().add(offset).cast::<libc::inotify_event>()) };
        let name_len = ev.len as usize;
        if name_len > 0 && offset + hdr_size + name_len <= bytes.len() {
            let name_slice = &bytes[offset + hdr_size..offset + hdr_size + name_len];
            if let Ok(cstr) = CStr::from_bytes_until_nul(name_slice) {
                if cstr.to_string_lossy() == target_name {
                    return true;
                }
            }
        }
        offset += hdr_size + name_len;
    }
    false
}

fn apply_reload(runtime: &Arc<AppRuntime>) {
    match load_config_with_retry(&runtime.config_path) {
        Ok(compiled) => {
            if let Some(ref w) = compiled.language_warning {
                logging::warn(w);
            }
            runtime.language_override.store(u8::MAX, Ordering::Release);
            runtime.config.store(Arc::new(compiled));
            if let Ok(mut e) = runtime.last_config_error.lock() {
                *e = None;
            }
            logging::info(&format!(
                "Config reloaded from '{}'",
                runtime.config_path.display()
            ));
            runtime.emit_signal(RuntimeSignal::ConfigReloaded);
            runtime.emit_signal(RuntimeSignal::ContextSync);
        }
        Err(err) => {
            if let Ok(mut e) = runtime.last_config_error.lock() {
                *e = Some(err.clone());
            }
            logging::error(&format!(
                "Config reload failed (keeping previous config): {err}"
            ));
            runtime.emit_signal(RuntimeSignal::ConfigError);
        }
    }
}
