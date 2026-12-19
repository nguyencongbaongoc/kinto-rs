//! Single-instance named mutex and local Named Pipe IPC for CLI/control commands.

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};

use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, LocalFree, ERROR_ALREADY_EXISTS, ERROR_BROKEN_PIPE, ERROR_PIPE_BUSY,
    ERROR_PIPE_CONNECTED, GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{
    GetTokenInformation, TokenUser, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY,
    TOKEN_USER,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FlushFileBuffers, ReadFile, WriteFile, OPEN_EXISTING, PIPE_ACCESS_DUPLEX,
};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, WaitNamedPipeW, PIPE_READMODE_MESSAGE,
    PIPE_TYPE_MESSAGE, PIPE_WAIT,
};
use windows_sys::Win32::System::Threading::{CreateMutexW, GetCurrentProcess, OpenProcessToken};

pub const MUTEX_NAME: &str = "Local\\kinto-rs-single-instance-v1";
pub const PIPE_NAME: &str = "\\\\.\\pipe\\kinto-rs-ipc-v1";

const PIPE_BUFFER_SIZE: u32 = 4096;
const PIPE_MAX_INSTANCES: u32 = 4;
const PIPE_WAIT_TIMEOUT_MS: u32 = 2000;

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

/// RAII guard for the process single-instance mutex.
pub struct SingleInstanceGuard {
    handle: HANDLE,
}

// SAFETY: Mutex is created with bInitialOwner=0; only handle lifetime is owned.
unsafe impl Send for SingleInstanceGuard {}

impl SingleInstanceGuard {
    /// Attempts to acquire the per-session single-instance mutex.
    ///
    /// Returns `Ok(None)` if another instance already holds it.
    pub fn try_acquire() -> Result<Option<Self>, String> {
        let name_w = to_wide(MUTEX_NAME);
        // SAFETY: Valid null-terminated UTF-16 name; default security attributes.
        let handle = unsafe { CreateMutexW(null(), 0, name_w.as_ptr()) };
        if handle.is_null() {
            let err = unsafe { GetLastError() };
            return Err(format!("CreateMutexW failed with error {err}"));
        }

        let err = unsafe { GetLastError() };
        if err == ERROR_ALREADY_EXISTS {
            unsafe {
                CloseHandle(handle);
            }
            return Ok(None);
        }

        Ok(Some(Self { handle }))
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        if !self.handle.is_null() && self.handle != INVALID_HANDLE_VALUE {
            unsafe {
                CloseHandle(self.handle);
            }
            self.handle = null_mut();
        }
    }
}

/// Sends a single command line to the running `kinto-rs` IPC server and returns its reply.
pub fn send_command(cmd: &str) -> Result<String, String> {
    let pipe_w = to_wide(PIPE_NAME);

    let handle = loop {
        // SAFETY: Valid wide pipe path and standard synchronous read/write flags.
        let h = unsafe {
            CreateFileW(
                pipe_w.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                null(),
                OPEN_EXISTING,
                0,
                null_mut(),
            )
        };
        if h != INVALID_HANDLE_VALUE {
            break h;
        }
        let err = unsafe { GetLastError() };
        if err == ERROR_PIPE_BUSY {
            let waited = unsafe { WaitNamedPipeW(pipe_w.as_ptr(), PIPE_WAIT_TIMEOUT_MS) };
            if waited != 0 {
                continue;
            }
        }
        return Err(format!("failed to connect to kinto-rs IPC pipe (error {err})"));
    };

    let result = (|| {
        let mut payload = cmd.trim_end_matches(['\r', '\n']).to_string();
        payload.push('\n');
        let bytes = payload.as_bytes();
        let mut written: u32 = 0;

        let ok = unsafe { WriteFile(handle, bytes.as_ptr(), bytes.len() as u32, &mut written, null_mut()) };
        if ok == 0 {
            let err = unsafe { GetLastError() };
            return Err(format!("IPC WriteFile failed with error {err}"));
        }

        let mut buf = [0u8; PIPE_BUFFER_SIZE as usize];
        let mut read: u32 = 0;
        let ok = unsafe {
            ReadFile(
                handle,
                buf.as_mut_ptr(),
                buf.len() as u32,
                &mut read,
                null_mut(),
            )
        };
        if ok == 0 {
            let err = unsafe { GetLastError() };
            if err != ERROR_BROKEN_PIPE && read == 0 {
                return Err(format!("IPC ReadFile failed with error {err}"));
            }
        }

        Ok(String::from_utf8_lossy(&buf[..read as usize])
            .trim()
            .to_string())
    })();

    unsafe {
        CloseHandle(handle);
    }

    result
}

/// Background Named Pipe server handle.
pub struct IpcServerHandle {
    stop_flag: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

/// Handler callback invoked for each incoming IPC command line.
pub type IpcHandler = Arc<dyn Fn(&str) -> Result<String, String> + Send + Sync>;

impl IpcServerHandle {
    /// Starts the Named Pipe server thread invoking `handler` for each command.
    pub fn start(handler: IpcHandler) -> Result<Self, String> {
        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_for_thread = Arc::clone(&stop_flag);

        let thread = thread::Builder::new()
            .name("kinto-ipc".to_string())
            .spawn(move || run_ipc_server(stop_for_thread, handler))
            .map_err(|e| format!("failed to spawn IPC server thread: {e}"))?;

        Ok(Self {
            stop_flag,
            thread: Some(thread),
        })
    }

    /// Signals the server to stop, unblocks `ConnectNamedPipe`, and joins the thread.
    pub fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::Release);

        // Wake the blocking ConnectNamedPipe call with a dummy connection.
        let pipe_w = to_wide(PIPE_NAME);
        unsafe {
            let h = CreateFileW(
                pipe_w.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                null(),
                OPEN_EXISTING,
                0,
                null_mut(),
            );
            if h != INVALID_HANDLE_VALUE {
                CloseHandle(h);
            }
        }

        if let Some(join) = self.thread.take() {
            let _ = join.join();
        }
    }
}

impl Drop for IpcServerHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

struct SecurityDescriptorGuard(PSECURITY_DESCRIPTOR);

impl Drop for SecurityDescriptorGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: Allocated by ConvertStringSecurityDescriptorToSecurityDescriptorW / LocalAlloc.
            unsafe {
                LocalFree(self.0);
            }
            self.0 = null_mut();
        }
    }
}

/// Queries the current process user SID and builds an explicit SDDL DACL/SACL
/// allowing the same user at Medium Integrity Level (non-elevated CLI) to
/// communicate with an Elevated (Task Scheduler `HighestAvailable`) instance.
fn build_user_pipe_sddl() -> Option<String> {
    let mut token: HANDLE = null_mut();
    // SAFETY: valid process handle and writable token handle pointer.
    let ok = unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) };
    if ok == 0 || token.is_null() {
        return None;
    }

    let mut needed: u32 = 0;
    unsafe {
        GetTokenInformation(token, TokenUser, null_mut(), 0, &mut needed);
    }
    if needed == 0 {
        unsafe {
            CloseHandle(token);
        }
        return None;
    }

    let mut buf = vec![0u8; needed as usize];
    let ok = unsafe {
        GetTokenInformation(token, TokenUser, buf.as_mut_ptr().cast(), needed, &mut needed)
    };
    unsafe {
        CloseHandle(token);
    }
    if ok == 0 {
        return None;
    }

    let token_user = unsafe { &*(buf.as_ptr().cast::<TOKEN_USER>()) };
    let mut sid_str_ptr: *mut u16 = null_mut();
    let ok = unsafe { ConvertSidToStringSidW(token_user.User.Sid, &mut sid_str_ptr) };
    if ok == 0 || sid_str_ptr.is_null() {
        return None;
    }

    let mut len = 0usize;
    unsafe {
        while *sid_str_ptr.add(len) != 0 {
            len += 1;
        }
        let sid = String::from_utf16_lossy(std::slice::from_raw_parts(sid_str_ptr, len));
        LocalFree(sid_str_ptr.cast());
        Some(format!(
            "D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;GRGW;;;{sid})S:(ML;;NW;;;ME)"
        ))
    }
}

fn create_pipe_security_descriptor() -> Option<SecurityDescriptorGuard> {
    let sddl = build_user_pipe_sddl()?;
    let sddl_w = to_wide(&sddl);
    let mut sd: PSECURITY_DESCRIPTOR = null_mut();
    // SAFETY: null-terminated UTF-16 SDDL string and writable output pointer.
    let ok = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl_w.as_ptr(),
            SDDL_REVISION_1,
            &mut sd,
            null_mut(),
        )
    };
    if ok == 0 || sd.is_null() {
        None
    } else {
        Some(SecurityDescriptorGuard(sd))
    }
}

fn run_ipc_server(stop_flag: Arc<AtomicBool>, handler: IpcHandler) {
    let pipe_w = to_wide(PIPE_NAME);
    let sd_guard = create_pipe_security_descriptor();

    while !stop_flag.load(Ordering::Acquire) {
        let sa = sd_guard.as_ref().map(|g| SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: g.0,
            bInheritHandle: 0,
        });
        let sa_ptr = sa.as_ref().map_or(null(), |s| s as *const SECURITY_ATTRIBUTES);

        let pipe = unsafe {
            CreateNamedPipeW(
                pipe_w.as_ptr(),
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_WAIT,
                PIPE_MAX_INSTANCES,
                PIPE_BUFFER_SIZE,
                PIPE_BUFFER_SIZE,
                0,
                sa_ptr,
            )
        };

        if pipe == INVALID_HANDLE_VALUE {
            break;
        }

        let connected = unsafe { ConnectNamedPipe(pipe, null_mut()) };
        let last_err = if connected == 0 {
            unsafe { GetLastError() }
        } else {
            0
        };

        if stop_flag.load(Ordering::Acquire) {
            unsafe {
                DisconnectNamedPipe(pipe);
                CloseHandle(pipe);
            }
            break;
        }

        if connected != 0 || last_err == ERROR_PIPE_CONNECTED {
            handle_client(pipe, &handler);
            unsafe {
                FlushFileBuffers(pipe);
                DisconnectNamedPipe(pipe);
            }
        }

        unsafe {
            CloseHandle(pipe);
        }
    }
}

fn handle_client(pipe: HANDLE, handler: &IpcHandler) {
    let mut buf = [0u8; PIPE_BUFFER_SIZE as usize];
    let mut read: u32 = 0;

    let ok = unsafe {
        ReadFile(
            pipe,
            buf.as_mut_ptr(),
            buf.len() as u32,
            &mut read,
            null_mut(),
        )
    };
    if ok == 0 || read == 0 {
        return;
    }

    let raw = String::from_utf8_lossy(&buf[..read as usize]);
    let cmd = raw.trim();
    if cmd.is_empty() {
        return;
    }

    let reply = match handler(cmd) {
        Ok(msg) => {
            if msg.is_empty() {
                "OK\n".to_string()
            } else {
                format!("OK: {msg}\n")
            }
        }
        Err(err) => format!("ERR: {err}\n"),
    };

    let out = reply.as_bytes();
    let mut written: u32 = 0;
    unsafe {
        WriteFile(pipe, out.as_ptr(), out.len() as u32, &mut written, null_mut());
    }
}
