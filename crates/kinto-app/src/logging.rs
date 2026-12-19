//! Thread-safe rolling file logger (`kinto-rs.log` + `kinto-rs.log.1`, 1 MB each).
//!
//! Zero external crate dependencies. Keystrokes are never logged unless the
//! caller explicitly enables `--trace-keys`.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

const MAX_LOG_BYTES: u64 = 1024 * 1024;
const LOG_FILE_NAME: &str = "kinto-rs.log";
const LOG_BACKUP_NAME: &str = "kinto-rs.log.1";

#[cfg(target_os = "windows")]
const LINE_ENDING: &str = "\r\n";
#[cfg(not(target_os = "windows"))]
const LINE_ENDING: &str = "\n";

struct RollingLogger {
    log_dir: PathBuf,
    current_path: PathBuf,
    backup_path: PathBuf,
    file: Option<File>,
    written_bytes: u64,
}

impl RollingLogger {
    fn new(log_dir: PathBuf) -> Self {
        let _ = fs::create_dir_all(&log_dir);
        let current_path = log_dir.join(LOG_FILE_NAME);
        let backup_path = log_dir.join(LOG_BACKUP_NAME);
        let written_bytes = fs::metadata(&current_path).map(|m| m.len()).unwrap_or(0);
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&current_path)
            .ok();
        Self {
            log_dir,
            current_path,
            backup_path,
            file,
            written_bytes,
        }
    }

    fn rotate_if_needed(&mut self, incoming_len: u64) {
        if self.written_bytes + incoming_len <= MAX_LOG_BYTES {
            return;
        }
        // Drop current handle before renaming on Windows.
        self.file.take();
        let _ = fs::remove_file(&self.backup_path);
        let _ = fs::rename(&self.current_path, &self.backup_path);
        let _ = fs::create_dir_all(&self.log_dir);
        self.written_bytes = 0;
        self.file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.current_path)
            .ok();
    }

    fn write_entry(&mut self, level: &str, msg: &str) {
        let ts = local_timestamp();
        let line = format!("[{ts}] [{level}] {msg}{LINE_ENDING}");
        let bytes = line.as_bytes();
        self.rotate_if_needed(bytes.len() as u64);

        if self.file.is_none() {
            let _ = fs::create_dir_all(&self.log_dir);
            self.file = OpenOptions::new()
                .create(true)
                .append(true)
                .open(&self.current_path)
                .ok();
        }

        if let Some(ref mut f) = self.file {
            if f.write_all(bytes).is_ok() {
                self.written_bytes += bytes.len() as u64;
                let _ = f.flush();
            }
        }
    }
}

static LOGGER: OnceLock<Mutex<RollingLogger>> = OnceLock::new();

#[cfg(target_os = "windows")]
fn local_timestamp() -> String {
    use windows_sys::Win32::Foundation::SYSTEMTIME;
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;

    let mut st = SYSTEMTIME {
        wYear: 0,
        wMonth: 0,
        wDayOfWeek: 0,
        wDay: 0,
        wHour: 0,
        wMinute: 0,
        wSecond: 0,
        wMilliseconds: 0,
    };
    // SAFETY: `st` is a valid writable SYSTEMTIME stack struct.
    unsafe {
        GetLocalTime(&mut st);
    }
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}",
        st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond, st.wMilliseconds
    )
}

#[cfg(target_os = "linux")]
fn local_timestamp() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};

    let dur = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let secs = dur.as_secs() as i64;
    let millis = dur.subsec_millis();
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: valid pointers to stack `time_t` and `tm`.
    unsafe {
        libc::localtime_r(&secs, &mut tm);
    }
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min,
        tm.tm_sec,
        millis
    )
}

/// Initializes the global rolling logger. Safe to call once; subsequent calls are no-ops.
pub fn init(log_dir: PathBuf) {
    let _ = LOGGER.set(Mutex::new(RollingLogger::new(log_dir)));
}

/// Writes an `INFO` log line.
pub fn info(msg: &str) {
    log_level("INFO", msg);
}

/// Writes a `WARN` log line.
pub fn warn(msg: &str) {
    log_level("WARN", msg);
}

/// Writes an `ERROR` log line.
pub fn error(msg: &str) {
    log_level("ERROR", msg);
}

/// Returns the active log file path, if initialized.
pub fn log_file_path() -> Option<PathBuf> {
    let lock = LOGGER.get()?;
    let guard = lock.lock().ok()?;
    Some(guard.current_path.clone())
}

fn log_level(level: &str, msg: &str) {
    if let Some(lock) = LOGGER.get() {
        if let Ok(mut guard) = lock.lock() {
            guard.write_entry(level, msg);
        }
    }
}
