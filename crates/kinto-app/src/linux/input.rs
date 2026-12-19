//! Linux evdev + uinput keyboard remapping loop with hotplug and panic-safe ungrab.

use std::collections::HashSet;
use std::fs::OpenOptions;
use std::io::Write as _;
use std::os::fd::AsRawFd;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use evdev::uinput::{VirtualDevice, VirtualDeviceBuilder};
use evdev::{AttributeSet, Device, EventType, InputEvent, Key};
use kinto_core::mapper::Engine;
use kinto_core::types::{
    is_extended_vk, ActionList, EngineCommand, KeyEvent, KeyboardProfile, SynthEvent,
};

use super::keymap::{evdev_key_to_vk, vk_to_evdev_key};
use crate::logging;
use crate::runtime::{AppRuntime, RuntimeSignal};

const VIRTUAL_DEVICE_NAME: &str = "kinto-rs virtual keyboard";
const MAX_GRABBED_FDS: usize = 32;
const POLL_TIMEOUT_MS: i32 = 250;
const HOTPLUG_RESCAN_INTERVAL: Duration = Duration::from_secs(2);

/// Linux `EVIOCGRAB` ioctl request number (`_IOW('E', 0x90, int)`).
const EVIOCGRAB_REQ: u64 = 0x4004_4590;

static GRABBED_FDS: [AtomicI32; MAX_GRABBED_FDS] =
    [const { AtomicI32::new(-1) }; MAX_GRABBED_FDS];
static UINPUT_FD: AtomicI32 = AtomicI32::new(-1);

const MOD_KEYS: [Key; 8] = [
    Key::KEY_LEFTCTRL,
    Key::KEY_RIGHTCTRL,
    Key::KEY_LEFTALT,
    Key::KEY_RIGHTALT,
    Key::KEY_LEFTSHIFT,
    Key::KEY_RIGHTSHIFT,
    Key::KEY_LEFTMETA,
    Key::KEY_RIGHTMETA,
];

fn register_grabbed_fd(fd: i32) {
    for slot in &GRABBED_FDS {
        if slot
            .compare_exchange(-1, fd, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
        {
            return;
        }
    }
}

fn unregister_grabbed_fd(fd: i32) {
    for slot in &GRABBED_FDS {
        let _ = slot.compare_exchange(fd, -1, Ordering::SeqCst, Ordering::SeqCst);
    }
}

/// Lock-free, allocation-free emergency cleanup safe to invoke from panic hooks.
pub fn emergency_ungrab_all() {
    const EV_SYN: u16 = 0;
    const EV_KEY: u16 = 1;
    const SYN_REPORT: u16 = 0;

    // Best-effort release of all virtual modifier keys before ungrabbing physical keyboards.
    let ufd = UINPUT_FD.load(Ordering::SeqCst);
    if ufd >= 0 {
        // SAFETY: libc::input_event is POD across glibc and musl (avoids touching time_t/timeval directly).
        let mut events: [libc::input_event; MOD_KEYS.len() + 1] = unsafe { std::mem::zeroed() };
        for (i, mod_key) in MOD_KEYS.iter().enumerate() {
            events[i].type_ = EV_KEY;
            events[i].code = mod_key.code();
            events[i].value = 0;
        }
        events[MOD_KEYS.len()].type_ = EV_SYN;
        events[MOD_KEYS.len()].code = SYN_REPORT;
        events[MOD_KEYS.len()].value = 0;
        // SAFETY: contiguous initialized input_event buffer; best-effort write to uinput fd.
        let _ = unsafe {
            libc::write(
                ufd,
                events.as_ptr().cast::<libc::c_void>(),
                std::mem::size_of_val(&events),
            )
        };
    }

    for slot in &GRABBED_FDS {
        let fd = slot.swap(-1, Ordering::SeqCst);
        if fd >= 0 {
            // SAFETY: best-effort EVIOCGRAB release; cast adapts glibc c_ulong / musl c_int.
            unsafe {
                libc::ioctl(fd, EVIOCGRAB_REQ as _, 0i32);
            }
        }
    }
}

/// Installs panic hook that releases grabbed keyboards immediately before logging.
pub fn install_panic_hook(log_dir: PathBuf) {
    let default_hook = std::panic::take_hook();
    let log_path = log_dir.join("kinto-rs.log");
    std::panic::set_hook(Box::new(move |info| {
        emergency_ungrab_all();
        if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&log_path) {
            let ts = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let _ = writeln!(file, "[{ts}] [PANIC] {info}");
            let _ = file.flush();
        }
        default_hook(info);
    }));
}

fn monotonic_ms() -> u64 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    unsafe {
        libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts);
    }
    (ts.tv_sec as u64)
        .saturating_mul(1000)
        .saturating_add((ts.tv_nsec as u64) / 1_000_000)
}

fn build_virtual_keyboard() -> Result<VirtualDevice, String> {
    let mut keys = AttributeSet::<Key>::new();
    for code in 1u16..=248u16 {
        keys.insert(Key::new(code));
    }
    VirtualDeviceBuilder::new()
        .map_err(|e| {
            format!(
                "failed to open /dev/uinput ({e}). Try: (1) `sudo modprobe uinput`, (2) run `packaging/linux/install.sh` to install udev rules and add your user to the 'input' group, and (3) log out and back in if you were newly added to the 'input' group."
            )
        })?
        .name(VIRTUAL_DEVICE_NAME)
        .with_keys(&keys)
        .map_err(|e| format!("failed to register virtual keys: {e}"))?
        .build()
        .map_err(|e| format!("failed to create uinput virtual keyboard: {e}"))
}

fn is_physical_keyboard(dev: &Device) -> bool {
    let name = dev.name().unwrap_or("");
    if name == VIRTUAL_DEVICE_NAME {
        return false;
    }
    let Some(keys) = dev.supported_keys() else {
        return false;
    };
    // Require basic alphanumeric + Enter + Space to exclude power buttons, mice, and media remotes.
    keys.contains(Key::KEY_A)
        && keys.contains(Key::KEY_Z)
        && keys.contains(Key::KEY_ENTER)
        && keys.contains(Key::KEY_SPACE)
}

struct GrabbedDevice {
    path: PathBuf,
    device: Device,
    fd: i32,
}

impl Drop for GrabbedDevice {
    fn drop(&mut self) {
        unregister_grabbed_fd(self.fd);
        let _ = self.device.ungrab();
    }
}

fn set_nonblocking(fd: i32) {
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFL, 0);
        if flags >= 0 {
            libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
        }
    }
}

fn scan_and_grab(devices: &mut Vec<GrabbedDevice>, known_paths: &mut HashSet<PathBuf>) {
    for (path, mut dev) in evdev::enumerate() {
        if known_paths.contains(&path) {
            continue;
        }
        if !is_physical_keyboard(&dev) {
            continue;
        }
        if let Err(err) = dev.grab() {
            logging::warn(&format!(
                "Could not grab keyboard '{}' ({}): {err}",
                dev.name().unwrap_or("unknown"),
                path.display()
            ));
            continue;
        }
        let fd = dev.as_raw_fd();
        set_nonblocking(fd);
        register_grabbed_fd(fd);
        logging::info(&format!(
            "Grabbed keyboard '{}' ({})",
            dev.name().unwrap_or("unknown"),
            path.display()
        ));
        known_paths.insert(path.clone());
        devices.push(GrabbedDevice {
            path,
            device: dev,
            fd,
        });
    }
}

fn release_all_mods_uinput(vdev: &mut VirtualDevice) {
    let events: Vec<InputEvent> = MOD_KEYS
        .iter()
        .map(|&k| InputEvent::new(EventType::KEY, k.code(), 0))
        .collect();
    let _ = vdev.emit(&events);
}

fn dispatch_actions(
    actions: &ActionList,
    vdev: &mut VirtualDevice,
    runtime: &Arc<AppRuntime>,
    unstick_flag: &AtomicBool,
    sync_flag: &AtomicBool,
) {
    let mut out_events: Vec<InputEvent> = Vec::with_capacity(actions.len());
    for action in actions.iter() {
        match *action {
            SynthEvent::Key { vk, is_down, .. } => {
                if let Some(key) = vk_to_evdev_key(vk) {
                    out_events.push(InputEvent::new(
                        EventType::KEY,
                        key.code(),
                        if is_down { 1 } else { 0 },
                    ));
                }
            }
            SynthEvent::Command(cmd) => match cmd {
                EngineCommand::ToggleEnabled => {
                    let next = !runtime.enabled.load(Ordering::Relaxed);
                    runtime.enabled.store(next, Ordering::Release);
                    if !next {
                        unstick_flag.store(true, Ordering::Release);
                    } else {
                        sync_flag.store(true, Ordering::Release);
                    }
                    runtime.emit_signal(RuntimeSignal::StateChanged);
                }
                EngineCommand::CycleProfile => {
                    let cfg = runtime.config.load();
                    let enabled = runtime.enabled.load(Ordering::Relaxed);
                    let cur = runtime.effective_profile();
                    if cfg.cycle_includes_paused {
                        if !enabled {
                            runtime.enabled.store(true, Ordering::Release);
                            runtime
                                .profile_override
                                .store(KeyboardProfile::Windows as u8, Ordering::Release);
                        } else if cur == KeyboardProfile::Chromebook {
                            runtime.enabled.store(false, Ordering::Release);
                        } else {
                            runtime
                                .profile_override
                                .store(cur.next_profile() as u8, Ordering::Release);
                        }
                    } else {
                        runtime
                            .profile_override
                            .store(cur.next_profile() as u8, Ordering::Release);
                        if !enabled {
                            runtime.enabled.store(true, Ordering::Release);
                        }
                    }
                    unstick_flag.store(true, Ordering::Release);
                    sync_flag.store(true, Ordering::Release);
                    runtime.emit_signal(RuntimeSignal::StateChanged);
                }
                EngineCommand::UnstickModifiers => {
                    unstick_flag.store(true, Ordering::Release);
                }
                EngineCommand::MinimizeActiveWindow | EngineCommand::HideActiveApp => {
                    // Window minimize/hide shortcuts are compositor-specific on Linux.
                }
            },
            SynthEvent::PassThrough | SynthEvent::Suppress => {}
        }
    }

    if !out_events.is_empty() {
        if let Err(err) = vdev.emit(&out_events) {
            logging::warn(&format!("uinput emit failed: {err}"));
        }
    }
}

/// Handle managing the Linux evdev/uinput worker thread.
pub struct InputEngineHandle {
    stop_flag: Arc<AtomicBool>,
    unstick_flag: Arc<AtomicBool>,
    sync_flag: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    _startup_note: Mutex<()>,
}

impl InputEngineHandle {
    pub fn start(runtime: Arc<AppRuntime>, stop_flag: Arc<AtomicBool>) -> Result<Self, String> {
        let mut vdev = build_virtual_keyboard()?;
        UINPUT_FD.store(vdev.as_raw_fd(), Ordering::SeqCst);

        let unstick_flag = Arc::new(AtomicBool::new(false));
        let sync_flag = Arc::new(AtomicBool::new(false));

        let stop_t = Arc::clone(&stop_flag);
        let unstick_t = Arc::clone(&unstick_flag);
        let sync_t = Arc::clone(&sync_flag);

        let thread = thread::Builder::new()
            .name("kinto-evdev".to_string())
            .spawn(move || {
                run_input_loop(&mut vdev, runtime, stop_t, unstick_t, sync_t);
                UINPUT_FD.store(-1, Ordering::SeqCst);
            })
            .map_err(|e| format!("failed to spawn Linux input thread: {e}"))?;

        Ok(Self {
            stop_flag,
            unstick_flag,
            sync_flag,
            thread: Some(thread),
            _startup_note: Mutex::new(()),
        })
    }

    pub fn request_unstick(&self) {
        self.unstick_flag.store(true, Ordering::Release);
    }

    pub fn request_context_sync(&self) {
        self.sync_flag.store(true, Ordering::Release);
    }

    pub fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::Release);
        if let Some(join) = self.thread.take() {
            let _ = join.join();
        }
        emergency_ungrab_all();
    }
}

impl Drop for InputEngineHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

fn run_input_loop(
    vdev: &mut VirtualDevice,
    runtime: Arc<AppRuntime>,
    stop_flag: Arc<AtomicBool>,
    unstick_flag: Arc<AtomicBool>,
    sync_flag: Arc<AtomicBool>,
) {
    let mut devices: Vec<GrabbedDevice> = Vec::new();
    let mut known_paths: HashSet<PathBuf> = HashSet::new();
    scan_and_grab(&mut devices, &mut known_paths);

    if devices.is_empty() {
        logging::warn("No physical keyboards grabbed yet. Check 'input' group membership and /dev/input/event* permissions.");
    }

    let mut engine = Engine::new();
    let mut last_enabled = runtime.effective_enabled();
    let mut last_scan = Instant::now();
    let mut poll_fds: Vec<libc::pollfd> = Vec::with_capacity(MAX_GRABBED_FDS);

    while !stop_flag.load(Ordering::Acquire) {
        if unstick_flag.swap(false, Ordering::AcqRel) {
            let cfg = runtime.config.load();
            let actions = engine.reset_modifiers(0);
            dispatch_actions(&actions, vdev, &runtime, &unstick_flag, &sync_flag);
            let _ = cfg;
            release_all_mods_uinput(vdev);
        }

        if sync_flag.swap(false, Ordering::AcqRel) {
            let cfg = runtime.config.load();
            let ctx = runtime.load_context();
            let profile = runtime.effective_profile();
            let actions = engine.on_context_change(ctx, profile, &cfg);
            if !actions.is_empty() {
                dispatch_actions(&actions, vdev, &runtime, &unstick_flag, &sync_flag);
            }
        }

        if last_scan.elapsed() >= HOTPLUG_RESCAN_INTERVAL {
            scan_and_grab(&mut devices, &mut known_paths);
            last_scan = Instant::now();
        }

        poll_fds.clear();
        for g in &devices {
            poll_fds.push(libc::pollfd {
                fd: g.fd,
                events: libc::POLLIN,
                revents: 0,
            });
        }

        if poll_fds.is_empty() {
            thread::sleep(Duration::from_millis(250));
            continue;
        }

        let ready = unsafe {
            libc::poll(
                poll_fds.as_mut_ptr(),
                poll_fds.len() as libc::nfds_t,
                POLL_TIMEOUT_MS,
            )
        };

        let now_ms = monotonic_ms();
        {
            let cfg = runtime.config.load();
            let tick_actions = engine.tick(now_ms, &cfg);
            if !tick_actions.is_empty() {
                dispatch_actions(&tick_actions, vdev, &runtime, &unstick_flag, &sync_flag);
            }
        }

        if ready <= 0 {
            continue;
        }

        let mut removed_indices: Vec<usize> = Vec::new();
        for (idx, pfd) in poll_fds.iter().enumerate() {
            if (pfd.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL)) != 0 {
                removed_indices.push(idx);
                continue;
            }
            if (pfd.revents & libc::POLLIN) == 0 {
                continue;
            }

            let fetch_res = devices[idx].device.fetch_events();
            let Ok(events) = fetch_res else {
                removed_indices.push(idx);
                continue;
            };

            let collected: Vec<InputEvent> = events.collect();
            for ev in collected {
                if ev.event_type() != EventType::KEY {
                    let _ = vdev.emit(&[ev]);
                    continue;
                }

                // Value 2 is kernel auto-repeat; pass straight through for natural key repeat.
                let val = ev.value();
                if val == 2 {
                    let _ = vdev.emit(&[ev]);
                    continue;
                }

                let key = Key::new(ev.code());
                let Some(vk_code) = evdev_key_to_vk(key) else {
                    let _ = vdev.emit(&[ev]);
                    continue;
                };

                let cfg = runtime.config.load();
                let enabled = runtime.effective_enabled();
                if !enabled {
                    if last_enabled {
                        last_enabled = false;
                        let reset = engine.reset_modifiers(0);
                        dispatch_actions(&reset, vdev, &runtime, &unstick_flag, &sync_flag);
                    }
                    let _ = vdev.emit(&[ev]);
                    continue;
                }
                last_enabled = true;

                let key_event = KeyEvent {
                    vk: vk_code,
                    scan_code: ev.code(),
                    is_down: val != 0,
                    is_extended: is_extended_vk(vk_code),
                    is_injected: false,
                    extra_info: 0,
                    timestamp_ms: monotonic_ms(),
                };
                let ctx = runtime.load_context();
                let profile = runtime.effective_profile();
                let actions = engine.process_key(key_event, ctx, profile, &cfg);

                if runtime.trace_keys.load(Ordering::Relaxed) {
                    logging::info(&format!(
                        "trace evdev={} vk=0x{:02X} down={} -> {:?}",
                        ev.code(),
                        vk_code,
                        val != 0,
                        actions
                    ));
                }

                if actions.is_empty() || actions.iter().all(|a| matches!(a, SynthEvent::PassThrough))
                {
                    let _ = vdev.emit(&[ev]);
                } else {
                    dispatch_actions(&actions, vdev, &runtime, &unstick_flag, &sync_flag);
                }
            }
        }

        for idx in removed_indices.into_iter().rev() {
            let removed = devices.swap_remove(idx);
            known_paths.remove(&removed.path);
            logging::info(&format!("Keyboard disconnected ({})", removed.path.display()));
            drop(removed);
        }
    }

    let reset = engine.reset_modifiers(0);
    dispatch_actions(&reset, vdev, &runtime, &unstick_flag, &sync_flag);
    release_all_mods_uinput(vdev);
    devices.clear();
    logging::info("Linux evdev/uinput loop stopped cleanly");
}
