//! GyroAim: DualSense / DualShock 4 gyro aiming for GTA VI under VODKA / larp.
//! A mod DLL (`mods` folder beside the runner).
//!
//! A thread of ours reads the pad's HID input reports through its own handle
//! (the runner keeps reading its own), turns the gyro into camera turns
//! ([`motion`]) and, while the player aims, sends them as relative mouse
//! counts (`SendInput`). The runner's native 1:1 mouse look adds those to
//! the title's camera, scaled by the zoom, exactly as it does a mouse's. So
//! the gyro works wherever the mouse aims, and nothing in the runner or the
//! title is patched.
//!
//! "Aiming" ([`config::Activate`]): L2 held, and on Xbox Series build
//! 1.0.2.1 the title's own reticle state ([`game`]). The microphone mute
//! button or F11 switches the gyro off and on in game.
//!
//! Sensor layouts: Linux `hid-playstation.c`. Gyro math and the reticle
//! addresses: larpcity/larp PR #2759 (GPL-3.0-or-later).
#![allow(clippy::missing_safety_doc, non_snake_case)]

pub mod config;
pub mod motion;
pub mod report;

#[cfg(windows)]
pub mod game;
#[cfg(windows)]
pub mod hid;

#[cfg(windows)]
mod run {
    use std::ffi::c_void;
    use std::io::Write as _;
    use std::path::PathBuf;
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};

    use windows_sys::Win32::System::LibraryLoader::GetModuleFileNameW;
    use windows_sys::Win32::System::SystemInformation::GetTickCount64;
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::System::Diagnostics::Debug::Beep;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_MOVE, MOUSEINPUT, SendInput,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

    use crate::config::{self, Activate, Config, MouseLook, ToggleButton, Watched};
    use crate::motion::{Counts, MAX_DT_S, Processor, Shaper};
    use crate::{game, hid, report};

    /// How often the files and the title's image are looked at again.
    const HOUSEKEEPING: Duration = Duration::from_secs(1);
    /// How long the answer to "is our window in front" is kept.
    const FOREGROUND_FOR: Duration = Duration::from_millis(100);

    static LOG: OnceLock<Mutex<Option<std::fs::File>>> = OnceLock::new();

    fn log(line: &str) {
        if let Some(log) = LOG.get() {
            if let Some(file) = log.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
                // SAFETY: a plain query.
                let _ = writeln!(file, "[{:>9} ms] {line}", unsafe { GetTickCount64() });
                let _ = file.flush();
            }
        }
    }

    /// The DLL's own folder.
    fn module_dir(module: *mut c_void) -> Option<PathBuf> {
        let mut name = [0u16; 1024];
        // SAFETY: a buffer of the stated length.
        let n = unsafe { GetModuleFileNameW(module, name.as_mut_ptr(), name.len() as u32) } as usize;
        PathBuf::from(String::from_utf16_lossy(&name[..n])).parent().map(PathBuf::from)
    }

    fn our_window_in_front() -> bool {
        // SAFETY: plain queries.
        unsafe {
            let window = GetForegroundWindow();
            let mut pid = 0;
            !window.is_null() && GetWindowThreadProcessId(window, &mut pid) != 0 && pid == GetCurrentProcessId()
        }
    }

    /// One relative mouse move. (Windows merges moves sent in quick
    /// succession anyway, so the counts go out as one event.)
    fn send_mouse(dx: i32, dy: i32) {
        if dx == 0 && dy == 0 {
            return;
        }
        let event = INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 { mi: MOUSEINPUT { dx, dy, mouseData: 0, dwFlags: MOUSEEVENTF_MOVE, time: 0, dwExtraInfo: 0 } },
        };
        // SAFETY: one INPUT.
        unsafe { SendInput(1, &event, size_of::<INPUT>() as i32) };
    }

    /// What does not depend on which pad is connected.
    struct State {
        config: Watched<Config>,
        look: Watched<MouseLook>,
        bindings: Vec<PathBuf>,
        /// The title's image and whether it is the build whose addresses we know.
        image: Option<(usize, bool)>,
        housekept: Option<Instant>,
        foreground: (Instant, bool),
        active: bool,
        activations: u32,
        /// The player's in-game switch; starts as the file's `Enabled`.
        switched_on: Option<bool>,
        /// The toggle button or key was down at the last report.
        toggle_held: bool,
    }

    impl State {
        fn housekeeping(&mut self) {
            let now = Instant::now();
            if self.housekept.is_some_and(|at| now.duration_since(at) < HOUSEKEEPING) {
                return;
            }
            self.housekept = Some(now);
            if self.config.refresh(config::parse) {
                log(&format!("settings: {:?}", self.config.value));
                // The file's `Enabled` wins again whenever the file changes.
                self.switched_on = Some(self.config.value.enabled);
            }
            if self.look.path().is_none() {
                if let Some(found) = self.bindings.iter().find(|p| p.is_file()) {
                    self.look = Watched::new(Some(found.clone()));
                    log(&format!("the runner's mouse look is read from {}", found.display()));
                }
            }
            if self.look.refresh(config::parse_bindings) {
                log(&format!("the runner's mouse look: {:?}", self.look.value));
            }
            if self.image.is_none() {
                if let Some(base) = game::find_image() {
                    let build = game::build_of(base);
                    let known = build == Some(game::BUILD);
                    log(&format!(
                        "game image at {base:#x}, build {build:?}: {}",
                        if known { "aiming is read from the game" } else { "not 1.0.2.1, aiming is L2 alone" }
                    ));
                    self.image = Some((base, known));
                }
            }
        }

        fn in_front(&mut self) -> bool {
            let now = Instant::now();
            if now.duration_since(self.foreground.0) >= FOREGROUND_FOR {
                self.foreground = (now, our_window_in_front());
            }
            self.foreground.1
        }

        /// Flips the in-game switch when the toggle button or key goes down.
        fn watch_toggle(&mut self, sample: &report::Sample) {
            let c = self.config.value;
            let button = match c.toggle_button {
                ToggleButton::Mute => sample.mute,
                ToggleButton::Ps => sample.ps,
                ToggleButton::None => false,
            };
            // SAFETY: a plain query.
            let key = c.toggle_key.is_some_and(|vk| unsafe { GetAsyncKeyState(i32::from(vk)) } < 0);
            let held = (button || key) && self.in_front();
            if held && !self.toggle_held {
                let on = !self.switched_on.unwrap_or(c.enabled);
                self.switched_on = Some(on);
                log(if on { "switched on in game" } else { "switched off in game" });
                if c.toggle_sound {
                    // Off the sensor thread: the beep lasts as long as it sounds.
                    let _ = std::thread::Builder::new().spawn(move || {
                        // SAFETY: a plain call.
                        unsafe { Beep(if on { 1175 } else { 587 }, 110) };
                    });
                }
            }
            self.toggle_held = held;
        }

        fn wanted(&mut self, l2: u8) -> bool {
            let c = self.config.value;
            if !self.switched_on.unwrap_or(c.enabled) || !self.in_front() {
                return false;
            }
            let held = f32::from(l2) / 255.0 >= c.l2_threshold;
            match c.activate {
                Activate::Always => true,
                Activate::L2 => held,
                Activate::Aim => held && self.image.is_none_or(|(base, known)| !known || game::aiming(base)),
            }
        }
    }

    /// Reads `device` until it goes away.
    fn session(mut device: hid::Device, state: &mut State) {
        let (pad, bluetooth) = (device.pad, device.bluetooth);
        log(&format!("{} connected over {}", pad.name(), if bluetooth { "Bluetooth" } else { "USB" }));
        let mut processor = Processor::new();
        let mut shaper = Shaper::default();
        let mut counts = Counts::default();
        let mut last: Option<(report::Sample, Instant)> = None;
        let mut calibrated = false;
        let mut sensors_seen = false;
        loop {
            state.housekeeping();
            let sample = match device.read(500) {
                hid::Read::Gone => break,
                hid::Read::Quiet => {
                    last = None;
                    shaper.clear();
                    continue;
                }
                hid::Read::Report(bytes) => report::parse(pad, bytes, bluetooth),
            };
            let Some(sample) = sample else { continue };
            if !sensors_seen {
                sensors_seen = true;
                log("motion sensor reports are arriving");
            }
            let now = Instant::now();
            // The pad's own clock when it gives a plausible step, ours otherwise;
            // nothing across a gap.
            let dt = last.and_then(|(before, at)| {
                let ours = now.duration_since(at).as_secs_f32();
                (ours < 0.2).then(|| sample.seconds_since(&before).unwrap_or(ours.min(MAX_DT_S)))
            });
            last = Some((sample, now));
            let Some(dt) = dt else { continue };
            let c = state.config.value;
            let rates = processor.rates(sample.gyro, sample.accel, dt, c.yaw_axis);
            let (heading, pitch) = shaper.turn(rates, dt, &c.tuning);
            state.watch_toggle(&sample);
            if !calibrated && processor.bias().1 {
                calibrated = true;
                log(&format!("gyro offset measured while the pad lay still: {:.1?} counts", processor.bias().0));
            }
            let wanted = state.wanted(sample.l2);
            if wanted != state.active {
                state.active = wanted;
                counts.clear();
                if wanted {
                    state.activations += 1;
                    if state.activations <= 5 {
                        log("aiming: the gyro moves the camera (logged the first 5 times)");
                    }
                }
            }
            if !wanted {
                continue;
            }
            let heading = if c.invert_x { -heading } else { heading };
            let pitch = if c.invert_y { -pitch } else { pitch };
            let look = state.look.value;
            let (dx, dy) = counts.take(heading, pitch, look.rad_per_count, look.invert_y);
            send_mouse(dx, dy);
        }
        state.active = false;
        log(&format!("{} disconnected", pad.name()));
    }

    fn run(dir: Option<PathBuf>) {
        let ini = dir.as_ref().map(|d| d.join("GyroAim.ini"));
        if let Some(path) = ini.as_ref().filter(|p| !p.exists()) {
            match std::fs::write(path, config::DEFAULT_INI) {
                Ok(()) => log(&format!("wrote the default settings to {}", path.display())),
                Err(e) => log(&format!("could not write {}: {e} (using the defaults)", path.display())),
            }
        }
        let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(PathBuf::from));
        let bindings = config::bindings_candidates(
            std::env::var_os("LARP_MNK_BINDINGS").map(PathBuf::from),
            exe_dir.as_deref(),
            std::env::var_os("LOCALAPPDATA").map(PathBuf::from).as_deref(),
        );
        let mut state = State {
            config: Watched::new(ini),
            look: Watched::new(None),
            bindings,
            image: None,
            housekept: None,
            foreground: (Instant::now(), false),
            active: false,
            activations: 0,
            switched_on: None,
            toggle_held: false,
        };
        let mut told = false;
        loop {
            state.housekeeping();
            match hid::open_first() {
                Some(device) => {
                    told = false;
                    session(device, &mut state);
                }
                None => {
                    if !told {
                        told = true;
                        log("no DualSense or DualShock 4 found; looking every 2 s");
                    }
                    std::thread::sleep(Duration::from_secs(2));
                }
            }
        }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "system" fn DllMain(module: *mut c_void, reason: u32, _reserved: *mut c_void) -> i32 {
        if reason == 1 {
            let dir = module_dir(module);
            let file = dir.as_ref().and_then(|d| std::fs::File::create(d.join("GyroAim.log")).ok());
            let _ = LOG.set(Mutex::new(file));
            log(concat!("GyroAim ", env!("CARGO_PKG_VERSION"), " loaded"));
            let _ = std::thread::Builder::new().name("gyroaim".into()).spawn(move || run(dir));
        }
        1
    }
}
