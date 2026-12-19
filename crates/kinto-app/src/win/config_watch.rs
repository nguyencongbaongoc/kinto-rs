//! Config file loading, atomic comment-preserving mutation, and Win32 live hot-reload.

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_IO_PENDING, ERROR_OPERATION_ABORTED, HANDLE,
    INVALID_HANDLE_VALUE, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, ReadDirectoryChangesW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OVERLAPPED,
    FILE_LIST_DIRECTORY, FILE_NOTIFY_CHANGE_CREATION, FILE_NOTIFY_CHANGE_FILE_NAME,
    FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE, FILE_NOTIFY_INFORMATION,
    FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::System::Threading::{
    CreateEventW, ResetEvent, SetEvent, WaitForMultipleObjects, INFINITE,
};

use crate::config_common::load_config_with_retry;
use crate::logging;
use crate::runtime::{AppRuntime, RuntimeSignal};

const DEBOUNCE_WINDOW: Duration = Duration::from_millis(200);
const WATCH_BUFFER_BYTES: usize = 16 * 1024;
const WAIT_OBJECT_1: u32 = WAIT_OBJECT_0 + 1;

fn to_wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(Some(0)).collect()
}

struct SendHandle(HANDLE);
// SAFETY: Win32 event handles are safe to signal from another thread via SetEvent.
unsafe impl Send for SendHandle {}

/// Background watcher monitoring `config_path`'s directory for changes via
/// overlapped `ReadDirectoryChangesW` with 200 ms debounce.
pub struct ConfigWatcher {
    stop_flag: Arc<AtomicBool>,
    stop_event: SendHandle,
    thread: Option<JoinHandle<()>>,
}

impl ConfigWatcher {
    /// Starts watching `runtime.config_path` for live changes.
    pub fn start(runtime: Arc<AppRuntime>) -> Result<Self, String> {
        let config_path = runtime.config_path.clone();
        let watch_dir = match config_path.parent() {
            Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
            _ => std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
        };
        let target_name = config_path
            .file_name()
            .map(|n| n.to_string_lossy().to_ascii_lowercase())
            .ok_or_else(|| {
                format!(
                    "config path '{}' has no filename",
                    config_path.display()
                )
            })?;

        // Manual-reset event used exclusively to wake the watcher on shutdown.
        let stop_raw = unsafe { CreateEventW(null(), 1, 0, null()) };
        if stop_raw.is_null() {
            let err = unsafe { GetLastError() };
            return Err(format!("CreateEventW(stop) failed with error {err}"));
        }

        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_flag_thread = Arc::clone(&stop_flag);
        let stop_event_thread = stop_raw as usize;

        let thread = thread::Builder::new()
            .name("kinto-config-watch".to_string())
            .spawn(move || {
                watch_loop(
                    runtime,
                    watch_dir,
                    target_name,
                    stop_flag_thread,
                    stop_event_thread as HANDLE,
                );
            })
            .map_err(|e| {
                unsafe {
                    CloseHandle(stop_raw);
                }
                format!("failed to spawn config watcher thread: {e}")
            })?;

        Ok(Self {
            stop_flag,
            stop_event: SendHandle(stop_raw),
            thread: Some(thread),
        })
    }

    /// Signals the watcher thread to stop and waits for it to exit cleanly.
    pub fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::Release);
        if !self.stop_event.0.is_null() {
            unsafe {
                SetEvent(self.stop_event.0);
            }
        }
        if let Some(join) = self.thread.take() {
            let _ = join.join();
        }
        if !self.stop_event.0.is_null() {
            unsafe {
                CloseHandle(self.stop_event.0);
            }
            self.stop_event.0 = null_mut();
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
    target_name_lower: String,
    stop_flag: Arc<AtomicBool>,
    stop_event: HANDLE,
) {
    let dir_w = to_wide(watch_dir.as_os_str());
    let dir_handle = unsafe {
        CreateFileW(
            dir_w.as_ptr(),
            FILE_LIST_DIRECTORY,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
            null_mut(),
        )
    };
    if dir_handle == INVALID_HANDLE_VALUE {
        let err = unsafe { GetLastError() };
        logging::warn(&format!(
            "Config watcher disabled: CreateFileW('{}') failed (error {err})",
            watch_dir.display()
        ));
        return;
    }

    let io_event = unsafe { CreateEventW(null(), 1, 0, null()) };
    if io_event.is_null() {
        let err = unsafe { GetLastError() };
        logging::warn(&format!(
            "Config watcher disabled: CreateEventW(io) failed (error {err})"
        ));
        unsafe {
            CloseHandle(dir_handle);
        }
        return;
    }

    let notify_filter = FILE_NOTIFY_CHANGE_FILE_NAME
        | FILE_NOTIFY_CHANGE_LAST_WRITE
        | FILE_NOTIFY_CHANGE_SIZE
        | FILE_NOTIFY_CHANGE_CREATION;

    // 4-byte aligned buffer required by FILE_NOTIFY_INFORMATION.
    let mut buffer = vec![0u32; WATCH_BUFFER_BYTES / 4];
    let mut overlapped: OVERLAPPED = unsafe { std::mem::zeroed() };
    overlapped.hEvent = io_event;
    let mut pending_io = false;
    let mut debounce_deadline: Option<Instant> = None;

    while !stop_flag.load(Ordering::Acquire) {
        if !pending_io {
            unsafe {
                ResetEvent(io_event);
            }
            let mut bytes_returned: u32 = 0;
            let ok = unsafe {
                ReadDirectoryChangesW(
                    dir_handle,
                    buffer.as_mut_ptr().cast(),
                    (buffer.len() * 4) as u32,
                    0,
                    notify_filter,
                    &mut bytes_returned,
                    &mut overlapped,
                    None,
                )
            };
            if ok == 0 {
                let err = unsafe { GetLastError() };
                if err != ERROR_IO_PENDING {
                    logging::warn(&format!("ReadDirectoryChangesW failed with error {err}"));
                    break;
                }
            }
            pending_io = true;
        }

        let timeout_ms = match debounce_deadline {
            Some(deadline) => {
                let now = Instant::now();
                if deadline <= now {
                    0
                } else {
                    deadline.duration_since(now).as_millis().min(u32::MAX as u128) as u32
                }
            }
            None => INFINITE,
        };

        let handles = [stop_event, io_event];
        let wait_res = unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, timeout_ms) };

        if wait_res == WAIT_OBJECT_0 || stop_flag.load(Ordering::Acquire) {
            break;
        } else if wait_res == WAIT_OBJECT_1 {
            let mut transferred: u32 = 0;
            let ok = unsafe { GetOverlappedResult(dir_handle, &overlapped, &mut transferred, 0) };
            pending_io = false;
            if ok == 0 {
                let err = unsafe { GetLastError() };
                if err == ERROR_OPERATION_ABORTED {
                    break;
                }
                logging::warn(&format!("Config watcher GetOverlappedResult error {err}"));
                continue;
            }

            if buffer_matches_file(&buffer, transferred as usize, &target_name_lower) {
                debounce_deadline = Some(Instant::now() + DEBOUNCE_WINDOW);
            }
        } else if wait_res == WAIT_TIMEOUT {
            debounce_deadline = None;
            apply_reload(&runtime);
        } else {
            let err = unsafe { GetLastError() };
            logging::warn(&format!("Config watcher wait failed with error {err}"));
            break;
        }
    }

    if pending_io {
        unsafe {
            CancelIoEx(dir_handle, &overlapped);
            let mut transferred: u32 = 0;
            let _ = GetOverlappedResult(dir_handle, &overlapped, &mut transferred, 1);
        }
    }

    unsafe {
        CloseHandle(io_event);
        CloseHandle(dir_handle);
    }
}

fn buffer_matches_file(buffer: &[u32], bytes_transferred: usize, target_lower: &str) -> bool {
    if bytes_transferred == 0 {
        return false;
    }

    let base = buffer.as_ptr().cast::<u8>();
    let mut offset: usize = 0;

    while offset + std::mem::size_of::<FILE_NOTIFY_INFORMATION>() <= bytes_transferred {
        // SAFETY: `offset` is bounded by `bytes_transferred` and 4-byte aligned.
        let info = unsafe { &*(base.add(offset).cast::<FILE_NOTIFY_INFORMATION>()) };
        let name_bytes = info.FileNameLength as usize;
        let name_ptr = info.FileName.as_ptr();
        let name_units = name_bytes / 2;

        if offset + std::mem::size_of::<FILE_NOTIFY_INFORMATION>() - 2 + name_units * 2
            <= bytes_transferred
        {
            let slice = unsafe { std::slice::from_raw_parts(name_ptr, name_units) };
            let name = String::from_utf16_lossy(slice);
            if name.to_ascii_lowercase() == target_lower {
                return true;
            }
        }

        if info.NextEntryOffset == 0 {
            break;
        }
        offset = match offset.checked_add(info.NextEntryOffset as usize) {
            Some(next) => next,
            None => break,
        };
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
            if let Ok(mut err_slot) = runtime.last_config_error.lock() {
                *err_slot = None;
            }
            logging::info(&format!(
                "Config reloaded from '{}'",
                runtime.config_path.display()
            ));
            runtime.emit_signal(RuntimeSignal::ConfigReloaded);
            runtime.emit_signal(RuntimeSignal::ContextSync);
        }
        Err(err) => {
            if let Ok(mut err_slot) = runtime.last_config_error.lock() {
                *err_slot = Some(err.clone());
            }
            logging::error(&format!(
                "Config reload failed (keeping previous config): {err}"
            ));
            runtime.emit_signal(RuntimeSignal::ConfigError);
        }
    }
}
