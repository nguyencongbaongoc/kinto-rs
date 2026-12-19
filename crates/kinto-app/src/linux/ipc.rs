//! Linux Unix Domain Socket IPC server/client and flock-based single-instance guard.

use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

pub type IpcHandler = Arc<dyn Fn(&str) -> Result<String, String> + Send + Sync>;

fn verify_private_dir(path: &Path, uid: u32) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    if meta.file_type().is_symlink() || !meta.is_dir() || meta.uid() != uid {
        return false;
    }
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).is_ok()
}

fn ensure_private_dir(path: &Path, uid: u32) -> bool {
    match fs::symlink_metadata(path) {
        Ok(_) => verify_private_dir(path, uid),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let create_res = DirBuilder::new().mode(0o700).create(path);
            match create_res {
                Ok(()) => verify_private_dir(path, uid),
                Err(ce) if ce.kind() == std::io::ErrorKind::AlreadyExists => {
                    verify_private_dir(path, uid)
                }
                Err(_) => false,
            }
        }
        Err(_) => false,
    }
}

fn runtime_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("XDG_RUNTIME_DIR") {
        if !dir.is_empty() {
            return PathBuf::from(dir);
        }
    }
    let uid = unsafe { libc::getuid() };
    let fallback = PathBuf::from(format!("/tmp/kinto-rs-{uid}"));
    if ensure_private_dir(&fallback, uid) {
        return fallback;
    }

    eprintln!(
        "[kinto-rs] [WARN] Unsafe fallback runtime dir '{}' (symlink, non-directory, or wrong owner); falling back to per-PID directory",
        fallback.display()
    );
    let pid_fallback = PathBuf::from(format!("/tmp/kinto-rs-{uid}-{}", std::process::id()));
    let _ = ensure_private_dir(&pid_fallback, uid);
    pid_fallback
}

pub fn socket_path() -> PathBuf {
    runtime_dir().join("kinto-rs.sock")
}

fn lock_path() -> PathBuf {
    runtime_dir().join("kinto-rs.lock")
}

/// Exclusive `flock` guard ensuring a single running instance per user.
pub struct SingleInstanceGuard {
    _file: File,
}

impl SingleInstanceGuard {
    pub fn try_acquire() -> Result<Option<Self>, String> {
        let path = lock_path();
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(&path)
            .map_err(|e| format!("failed to open lock file '{}': {e}", path.display()))?;
        let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        if rc != 0 {
            let err = std::io::Error::last_os_error();
            if err.raw_os_error() == Some(libc::EWOULDBLOCK) {
                return Ok(None);
            }
            return Err(format!("flock failed: {err}"));
        }
        Ok(Some(Self { _file: file }))
    }
}

/// Sends a single command line over Unix Domain Socket to the running daemon.
pub fn send_command(cmd: &str) -> Result<String, String> {
    let sock = socket_path();
    let mut stream = UnixStream::connect(&sock)
        .map_err(|e| format!("failed to connect to '{}' ({e})", sock.display()))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let mut payload = cmd.trim_end_matches(['\r', '\n']).to_string();
    payload.push('\n');
    stream
        .write_all(payload.as_bytes())
        .map_err(|e| format!("IPC write failed: {e}"))?;
    let _ = stream.shutdown(std::net::Shutdown::Write);
    let mut buf = String::new();
    stream
        .read_to_string(&mut buf)
        .map_err(|e| format!("IPC read failed: {e}"))?;
    Ok(buf.trim().to_string())
}

pub struct IpcServerHandle {
    stop_flag: Arc<AtomicBool>,
    sock: PathBuf,
    thread: Option<JoinHandle<()>>,
}

impl IpcServerHandle {
    pub fn start(handler: IpcHandler) -> Result<Self, String> {
        let sock = socket_path();
        if let Some(parent) = sock.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::remove_file(&sock);

        let listener = UnixListener::bind(&sock)
            .map_err(|e| format!("failed to bind IPC socket '{}': {e}", sock.display()))?;
        let _ = fs::set_permissions(&sock, fs::Permissions::from_mode(0o600));
        let _ = listener.set_nonblocking(true);

        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_t = Arc::clone(&stop_flag);
        let thread = thread::Builder::new()
            .name("kinto-ipc-linux".to_string())
            .spawn(move || {
                while !stop_t.load(Ordering::Acquire) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
                            let mut buf = [0u8; 4096];
                            if let Ok(n) = stream.read(&mut buf) {
                                if n > 0 {
                                    let cmd = String::from_utf8_lossy(&buf[..n]);
                                    let reply = match handler(cmd.trim()) {
                                        Ok(msg) if msg.is_empty() => "OK\n".to_string(),
                                        Ok(msg) => format!("OK: {msg}\n"),
                                        Err(err) => format!("ERR: {err}\n"),
                                    };
                                    let _ = stream.write_all(reply.as_bytes());
                                }
                            }
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(80));
                        }
                        Err(_) => {
                            thread::sleep(Duration::from_millis(100));
                        }
                    }
                }
            })
            .map_err(|e| format!("failed to spawn IPC server thread: {e}"))?;

        Ok(Self {
            stop_flag,
            sock,
            thread: Some(thread),
        })
    }

    pub fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::Release);
        if let Some(join) = self.thread.take() {
            let _ = join.join();
        }
        let _ = fs::remove_file(&self.sock);
    }
}

impl Drop for IpcServerHandle {
    fn drop(&mut self) {
        self.stop();
    }
}
