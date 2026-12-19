//! Linux active window detection:
//! 1. Hyprland IPC (`HYPRLAND_INSTANCE_SIGNATURE`)
//! 2. Sway IPC (`SWAYSOCK`)
//! 3. Pure-Rust X11 (`x11rb`) reading `_NET_ACTIVE_WINDOW`, `WM_CLASS`, `_NET_WM_STATE`
//! 4. Safe Wayland fallback (GNOME/KDE/other compositors) without crashing.

use std::env;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use kinto_core::types::{ActiveContext, AppCategory};

use crate::logging;
use crate::runtime::{AppRuntime, RuntimeSignal};

pub struct ContextMonitor {
    stop_flag: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl ContextMonitor {
    pub fn start(runtime: Arc<AppRuntime>, stop_flag: Arc<AtomicBool>) -> Self {
        let stop_t = Arc::clone(&stop_flag);
        let thread = thread::Builder::new()
            .name("kinto-ctx-linux".to_string())
            .spawn(move || run_context_monitor(runtime, stop_t))
            .ok();
        Self { stop_flag, thread }
    }

    pub fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::Release);
        if let Some(join) = self.thread.take() {
            let _ = join.join();
        }
    }
}

impl Drop for ContextMonitor {
    fn drop(&mut self) {
        self.stop();
    }
}

fn apply_active_app(runtime: &Arc<AppRuntime>, app_class: &str, is_fullscreen: bool) {
    let app_lower = app_class.trim().to_ascii_lowercase();
    let cfg = runtime.config.load();
    let (category, hint) = cfg.classify_app(&app_lower, &app_lower, is_fullscreen);

    let ctx = ActiveContext {
        category,
        hint,
        is_fullscreen,
        is_remote_session: false,
    };
    let prev = runtime.active_context.swap(ctx.pack(), Ordering::AcqRel);

    if let Ok(mut cur) = runtime.current_app.lock() {
        cur.exe_name.clone_from(&app_lower);
        cur.class_name.clone_from(&app_lower);
        cur.category = category;
        cur.hint = hint;
    }
    if !app_lower.is_empty() {
        if let Ok(mut last) = runtime.last_user_app.lock() {
            *last = Some(app_lower);
        }
    }

    if prev != ctx.pack() {
        runtime.emit_signal(RuntimeSignal::ContextSync);
        runtime.emit_signal(RuntimeSignal::StateChanged);
    }
}

fn run_context_monitor(runtime: Arc<AppRuntime>, stop_flag: Arc<AtomicBool>) {
    if let Ok(sig) = env::var("HYPRLAND_INSTANCE_SIGNATURE") {
        if !sig.is_empty() {
            logging::info("Active window backend: Hyprland IPC");
            run_hyprland_monitor(&sig, &runtime, &stop_flag);
            return;
        }
    }

    if let Ok(sway_sock) = env::var("SWAYSOCK") {
        if !sway_sock.is_empty() {
            logging::info("Active window backend: Sway IPC");
            run_sway_monitor(&sway_sock, &runtime, &stop_flag);
            return;
        }
    }

    let wayland_display = env::var("WAYLAND_DISPLAY").unwrap_or_default();
    let x11_display = env::var("DISPLAY").unwrap_or_default();
    if wayland_display.is_empty() && !x11_display.is_empty() {
        logging::info("Active window backend: X11 (x11rb pure Rust)");
        run_x11_monitor(&runtime, &stop_flag);
        return;
    }

    logging::warn(
        "Wayland compositor does not expose active-window IPC (e.g. GNOME/KDE without extension). \
Falling back safely to GUI category; hotkeys/CLI/tray switching remain available.",
    );
    apply_active_app(&runtime, "", false);
    if let Ok(mut cur) = runtime.current_app.lock() {
        cur.category = AppCategory::Gui;
    }
    while !stop_flag.load(Ordering::Acquire) {
        thread::sleep(Duration::from_millis(500));
    }
}

fn hyprland_socket_path(sig: &str, name: &str) -> Option<PathBuf> {
    if let Ok(xdg) = env::var("XDG_RUNTIME_DIR") {
        let p = PathBuf::from(&xdg).join("hypr").join(sig).join(name);
        if p.exists() {
            return Some(p);
        }
    }
    let tmp = PathBuf::from("/tmp/hypr").join(sig).join(name);
    if tmp.exists() {
        Some(tmp)
    } else {
        None
    }
}

fn run_hyprland_monitor(sig: &str, runtime: &Arc<AppRuntime>, stop_flag: &AtomicBool) {
    // Query current active window once on startup.
    if let Some(cmd_sock) = hyprland_socket_path(sig, ".socket.sock") {
        if let Ok(mut stream) = UnixStream::connect(&cmd_sock) {
            let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
            let _ = stream.write_all(b"activewindow");
            let mut resp = String::new();
            let _ = stream.read_to_string(&mut resp);
            if let Some(cls) = parse_hypr_class(&resp) {
                apply_active_app(runtime, &cls, false);
            }
        }
    }

    let Some(ev_sock) = hyprland_socket_path(sig, ".socket2.sock") else {
        logging::warn("Hyprland .socket2.sock not found; staying in GUI fallback");
        return;
    };

    while !stop_flag.load(Ordering::Acquire) {
        match UnixStream::connect(&ev_sock) {
            Ok(mut stream) => {
                let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
                let mut buf = [0u8; 4096];
                let mut pending = String::new();
                while !stop_flag.load(Ordering::Acquire) {
                    match stream.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            pending.push_str(&String::from_utf8_lossy(&buf[..n]));
                            while let Some(pos) = pending.find('\n') {
                                let line = pending[..pos].trim().to_string();
                                pending.drain(..=pos);
                                if let Some(rest) = line.strip_prefix("activewindow>>") {
                                    let cls = rest.split(',').next().unwrap_or("");
                                    apply_active_app(runtime, cls, false);
                                }
                            }
                        }
                        Err(e)
                            if e.kind() == std::io::ErrorKind::WouldBlock
                                || e.kind() == std::io::ErrorKind::TimedOut =>
                        {
                            continue;
                        }
                        Err(_) => break,
                    }
                }
            }
            Err(_) => {
                thread::sleep(Duration::from_secs(1));
            }
        }
    }
}

fn parse_hypr_class(resp: &str) -> Option<String> {
    for line in resp.lines() {
        let trimmed = line.trim();
        if let Some(val) = trimmed.strip_prefix("class:") {
            return Some(val.trim().to_string());
        }
    }
    None
}

const SWAY_MAGIC: &[u8; 6] = b"i3-ipc";
const SWAY_CMD_SUBSCRIBE: u32 = 2;
const SWAY_CMD_GET_TREE: u32 = 4;

fn sway_send(stream: &mut UnixStream, msg_type: u32, payload: &[u8]) -> std::io::Result<()> {
    let mut header = [0u8; 14];
    header[..6].copy_from_slice(SWAY_MAGIC);
    header[6..10].copy_from_slice(&(payload.len() as u32).to_ne_bytes());
    header[10..14].copy_from_slice(&msg_type.to_ne_bytes());
    stream.write_all(&header)?;
    stream.write_all(payload)?;
    Ok(())
}

fn sway_recv(stream: &mut UnixStream) -> std::io::Result<(u32, String)> {
    let mut header = [0u8; 14];
    stream.read_exact(&mut header)?;
    if &header[..6] != SWAY_MAGIC {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "invalid sway ipc magic",
        ));
    }
    let len = u32::from_ne_bytes([header[6], header[7], header[8], header[9]]) as usize;
    let msg_type = u32::from_ne_bytes([header[10], header[11], header[12], header[13]]);
    if len > 8 * 1024 * 1024 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "sway ipc payload too large",
        ));
    }
    let mut body = vec![0u8; len];
    stream.read_exact(&mut body)?;
    Ok((msg_type, String::from_utf8_lossy(&body).into_owned()))
}

fn extract_json_string_field(json: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let start = json.find(&needle)?;
    let rest = &json[start + needle.len()..];
    let colon = rest.find(':')?;
    let after = rest[colon + 1..].trim_start();
    let quote = after.strip_prefix('"')?;
    let end = quote.find('"')?;
    Some(quote[..end].to_string())
}

fn run_sway_monitor(sock_path: &str, runtime: &Arc<AppRuntime>, stop_flag: &AtomicBool) {
    if let Ok(mut stream) = UnixStream::connect(sock_path) {
        let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
        if sway_send(&mut stream, SWAY_CMD_GET_TREE, b"").is_ok() {
            if let Ok((_, body)) = sway_recv(&mut stream) {
                if let Some(pos) = body.find("\"focused\": true") {
                    let window_slice = &body[pos.saturating_sub(200)..(pos + 600).min(body.len())];
                    let cls = extract_json_string_field(window_slice, "app_id")
                        .or_else(|| extract_json_string_field(window_slice, "class"))
                        .unwrap_or_default();
                    apply_active_app(runtime, &cls, false);
                }
            }
        }
    }

    while !stop_flag.load(Ordering::Acquire) {
        let Ok(mut stream) = UnixStream::connect(sock_path) else {
            thread::sleep(Duration::from_secs(1));
            continue;
        };
        let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
        if sway_send(&mut stream, SWAY_CMD_SUBSCRIBE, br#"["window"]"#).is_err() {
            thread::sleep(Duration::from_secs(1));
            continue;
        }
        let _ = sway_recv(&mut stream);

        while !stop_flag.load(Ordering::Acquire) {
            match sway_recv(&mut stream) {
                Ok((_, body)) => {
                    if body.contains("\"change\":\"focus\"") || body.contains("\"change\": \"focus\"")
                    {
                        let cls = extract_json_string_field(&body, "app_id")
                            .or_else(|| extract_json_string_field(&body, "class"))
                            .unwrap_or_default();
                        let fullscreen = body.contains("\"fullscreen_mode\":1")
                            || body.contains("\"fullscreen_mode\": 1");
                        apply_active_app(runtime, &cls, fullscreen);
                    }
                }
                Err(e)
                    if e.kind() == std::io::ErrorKind::WouldBlock
                        || e.kind() == std::io::ErrorKind::TimedOut =>
                {
                    continue;
                }
                Err(_) => break,
            }
        }
    }
}

fn sleep_interruptible(stop_flag: &AtomicBool, total_ms: u64) {
    let mut elapsed = 0u64;
    while elapsed < total_ms && !stop_flag.load(Ordering::Acquire) {
        let step = (total_ms - elapsed).min(200);
        thread::sleep(Duration::from_millis(step));
        elapsed += step;
    }
}

fn run_x11_monitor(runtime: &Arc<AppRuntime>, stop_flag: &AtomicBool) {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{
        AtomEnum, ChangeWindowAttributesAux, ConnectionExt, EventMask, Window,
    };

    let mut warned_outage = false;

    while !stop_flag.load(Ordering::Acquire) {
        let Ok((conn, screen_num)) = x11rb::connect(None) else {
            if !warned_outage {
                logging::warn(
                    "Failed to connect to X11 display; falling back safely to GUI category and retrying",
                );
                warned_outage = true;
            }
            sleep_interruptible(stop_flag, 1000);
            continue;
        };

        let root = conn.setup().roots[screen_num].root;
        let (Ok(net_active_cookie), Ok(net_wm_state_cookie), Ok(net_fs_cookie)) = (
            conn.intern_atom(false, b"_NET_ACTIVE_WINDOW"),
            conn.intern_atom(false, b"_NET_WM_STATE"),
            conn.intern_atom(false, b"_NET_WM_STATE_FULLSCREEN"),
        ) else {
            if !warned_outage {
                logging::warn("X11 atom request failed; retrying connection");
                warned_outage = true;
            }
            sleep_interruptible(stop_flag, 1000);
            continue;
        };
        let (Ok(net_active_r), Ok(net_wm_state_r), Ok(net_fs_r)) = (
            net_active_cookie.reply(),
            net_wm_state_cookie.reply(),
            net_fs_cookie.reply(),
        ) else {
            if !warned_outage {
                logging::warn("X11 atom reply failed; retrying connection");
                warned_outage = true;
            }
            sleep_interruptible(stop_flag, 1000);
            continue;
        };
        let net_active = net_active_r.atom;
        let net_wm_state = net_wm_state_r.atom;
        let net_fs = net_fs_r.atom;

        let _ = conn.change_window_attributes(
            root,
            &ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE),
        );
        let _ = conn.flush();

        if warned_outage {
            logging::info("X11 active window monitor reconnected");
            warned_outage = false;
        }

        let query_active = |conn: &x11rb::rust_connection::RustConnection| {
            let win: Window = conn
                .get_property(false, root, net_active, AtomEnum::WINDOW, 0, 1)
                .ok()
                .and_then(|c| c.reply().ok())
                .and_then(|r| r.value32().and_then(|mut it| it.next()))
                .unwrap_or(0);
            if win == 0 {
                return;
            }
            let wm_class = conn
                .get_property(false, win, AtomEnum::WM_CLASS, AtomEnum::STRING, 0, 64)
                .ok()
                .and_then(|c| c.reply().ok())
                .map(|r| {
                    let parts: Vec<&str> = r
                        .value
                        .split(|&b| b == 0)
                        .filter(|s| !s.is_empty())
                        .filter_map(|s| std::str::from_utf8(s).ok())
                        .collect();
                    parts.last().copied().unwrap_or("").to_string()
                })
                .unwrap_or_default();
            let is_fs = conn
                .get_property(false, win, net_wm_state, AtomEnum::ATOM, 0, 16)
                .ok()
                .and_then(|c| c.reply().ok())
                .and_then(|r| r.value32().map(|mut it| it.any(|a| a == net_fs)))
                .unwrap_or(false);
            apply_active_app(runtime, &wm_class, is_fs);
        };

        query_active(&conn);

        while !stop_flag.load(Ordering::Acquire) {
            match conn.poll_for_event() {
                Ok(Some(_)) => {
                    query_active(&conn);
                }
                Ok(None) => {
                    thread::sleep(Duration::from_millis(200));
                }
                Err(_) => {
                    if !warned_outage {
                        logging::warn("X11 connection error while polling events; retrying");
                        warned_outage = true;
                    }
                    sleep_interruptible(stop_flag, 1000);
                    break;
                }
            }
        }
    }
}
