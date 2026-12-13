//! `GyroAim.ini` beside the DLL (written with the defaults when missing, read
//! again whenever it changes), and the two values of the runner's
//! `bindings.ini` the mouse counts depend on.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::motion::{Tuning, YawAxis};

pub const DEFAULT_INI: &str = "\
# GyroAim: gyro aiming for DualSense / DualShock 4 under VODKA / larp.
# Saved changes apply within a second, also while the game runs.

# 1 = on when the game starts, 0 = off. In game, the toggle below switches it.
Enabled = 1

# Switch the gyro on and off in game (a high beep: on, a low one: off).
#   ToggleButton = mute (DualSense microphone button), ps (PS button) or none
#   ToggleKey    = a keyboard key F1 to F12, or none
ToggleButton = mute
ToggleKey = F11
ToggleSound = 1

# When the gyro moves the camera:
#   aim    = while L2 is held and the game says you are aiming (on other game builds: while L2 is held)
#   l2     = whenever L2 is held
#   always = all the time
Activate = aim

# How far the camera turns for a turn of the controller (1.0 = the same angle). 0.1 to 8.
# Slow movement uses Sensitivity, fast movement FastSensitivity, blending between
# FastFrom and FastAt (controller speed in degrees per second). Set both the same for no speed-up.
# Scoped and zoomed aim slow down with the zoom, as the mouse does.
Sensitivity = 1.5
FastSensitivity = 3.0
FastFrom = 15
FastAt = 90

# Up and down compared with left and right. 0.1 to 2.
VerticalScale = 0.8

# Hand shake. Movement slower than SmoothBelow (degrees per second) is averaged over SmoothMs
# milliseconds; faster movement is not delayed. 0 = off. Raise SmoothBelow if the crosshair trembles.
SmoothBelow = 4
SmoothMs = 100

# Holding still. Movement slower than SteadyBelow (degrees per second) is scaled down, so the
# crosshair rests when you do. 0 = off. Lower it if tiny corrections feel ignored.
SteadyBelow = 1.0

# Swap left/right or up/down.
InvertX = 0
InvertY = 0

# Which rotation turns the camera left and right:
#   player = about the real world's vertical, however the controller is held
#   yaw    = about the controller's own up axis (flat on a table: spinning it)
#   roll   = tilting it like a steering wheel
YawAxis = player

# How far L2 must be pressed, 0.02 to 1.
L2Threshold = 0.12
";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Activate {
    Aim,
    L2,
    Always,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToggleButton {
    None,
    Mute,
    Ps,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Config {
    pub enabled: bool,
    pub toggle_button: ToggleButton,
    /// A virtual key code (F1 to F12).
    pub toggle_key: Option<u8>,
    pub toggle_sound: bool,
    pub activate: Activate,
    pub tuning: Tuning,
    pub invert_x: bool,
    pub invert_y: bool,
    pub yaw_axis: YawAxis,
    pub l2_threshold: f32,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: true,
            toggle_button: ToggleButton::Mute,
            toggle_key: Some(0x7A),
            toggle_sound: true,
            activate: Activate::Aim,
            tuning: Tuning {
                slow_sensitivity: 1.5,
                fast_sensitivity: 3.0,
                fast_from: 15f32.to_radians(),
                fast_at: 90f32.to_radians(),
                vertical: 0.8,
                smooth_below: 4f32.to_radians(),
                smooth_s: 0.1,
                steady_below: 1f32.to_radians(),
            },
            invert_x: false,
            invert_y: false,
            yaw_axis: YawAxis::Player,
            l2_threshold: 0.12,
        }
    }
}

/// `Key = value` lines; `#` and `;` start a comment.
fn pairs(text: &str) -> impl Iterator<Item = (String, &str)> {
    text.lines().filter_map(|line| {
        let line = line.split(['#', ';']).next().unwrap_or("");
        let (key, value) = line.split_once('=')?;
        Some((key.trim().to_ascii_lowercase(), value.trim()))
    })
}

fn flag(value: &str) -> Option<bool> {
    match value.to_ascii_lowercase().as_str() {
        "1" | "on" | "true" | "yes" => Some(true),
        "0" | "off" | "false" | "no" => Some(false),
        _ => None,
    }
}

/// `F1` to `F12` as a virtual key code; `Some(None)` for `none`.
fn function_key(value: &str) -> Option<Option<u8>> {
    let lower = value.to_ascii_lowercase();
    if matches!(lower.as_str(), "none" | "off" | "0" | "") {
        return Some(None);
    }
    let n: u8 = lower.strip_prefix('f')?.parse().ok()?;
    (1..=12).contains(&n).then_some(Some(0x6F + n))
}

/// The settings in `text`; a key that is missing or does not read keeps its default.
pub fn parse(text: &str) -> Config {
    let mut c = Config::default();
    for (key, value) in pairs(text) {
        let lower = value.to_ascii_lowercase();
        let number = |low: f32, high: f32| value.parse::<f32>().ok().filter(|v| v.is_finite()).map(|v| v.clamp(low, high));
        let t = &mut c.tuning;
        match key.as_str() {
            "enabled" => c.enabled = flag(value).unwrap_or(c.enabled),
            "togglebutton" => {
                c.toggle_button = match lower.as_str() {
                    "mute" | "mic" => ToggleButton::Mute,
                    "ps" => ToggleButton::Ps,
                    "none" | "off" | "0" => ToggleButton::None,
                    _ => c.toggle_button,
                }
            }
            "togglekey" => c.toggle_key = function_key(value).unwrap_or(c.toggle_key),
            "togglesound" => c.toggle_sound = flag(value).unwrap_or(c.toggle_sound),
            "activate" => {
                c.activate = match lower.as_str() {
                    "aim" => Activate::Aim,
                    "l2" => Activate::L2,
                    "always" => Activate::Always,
                    _ => c.activate,
                }
            }
            "sensitivity" => t.slow_sensitivity = number(0.1, 8.0).unwrap_or(t.slow_sensitivity),
            "fastsensitivity" => t.fast_sensitivity = number(0.1, 8.0).unwrap_or(t.fast_sensitivity),
            "fastfrom" => t.fast_from = number(0.0, 720.0).map_or(t.fast_from, f32::to_radians),
            "fastat" => t.fast_at = number(0.0, 720.0).map_or(t.fast_at, f32::to_radians),
            "verticalscale" => t.vertical = number(0.1, 2.0).unwrap_or(t.vertical),
            "smoothbelow" => t.smooth_below = number(0.0, 90.0).map_or(t.smooth_below, f32::to_radians),
            "smoothms" => t.smooth_s = number(0.0, 500.0).map_or(t.smooth_s, |ms| ms / 1000.0),
            "steadybelow" => t.steady_below = number(0.0, 30.0).map_or(t.steady_below, f32::to_radians),
            "invertx" => c.invert_x = flag(value).unwrap_or(c.invert_x),
            "inverty" => c.invert_y = flag(value).unwrap_or(c.invert_y),
            "yawaxis" => {
                c.yaw_axis = match lower.as_str() {
                    "player" => YawAxis::Player,
                    "yaw" => YawAxis::Yaw,
                    "roll" => YawAxis::Roll,
                    _ => c.yaw_axis,
                }
            }
            "l2threshold" => c.l2_threshold = number(0.02, 1.0).unwrap_or(c.l2_threshold),
            _ => {}
        }
    }
    c
}

/// How the runner's mouse look reads a count.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MouseLook {
    /// Radians per mouse count (`AimSensitivity`).
    pub rad_per_count: f32,
    /// Up and down swapped (`InvertY`).
    pub invert_y: bool,
}

impl Default for MouseLook {
    fn default() -> Self {
        // The runner's own defaults.
        Self { rad_per_count: 0.0015, invert_y: false }
    }
}

pub fn parse_bindings(text: &str) -> MouseLook {
    let mut m = MouseLook::default();
    for (key, value) in pairs(text) {
        match key.as_str() {
            "aimsensitivity" => {
                if let Some(v) = value.parse::<f32>().ok().filter(|v| v.is_finite() && *v > 0.0) {
                    // The runner's own clamp.
                    m.rad_per_count = v.clamp(0.00005, 0.05);
                }
            }
            "inverty" => m.invert_y = flag(value).unwrap_or(m.invert_y),
            _ => {}
        }
    }
    m
}

/// Where the runner's `bindings.ini` is looked for: the file named by
/// `LARP_MNK_BINDINGS`, the runner's folder, `%LOCALAPPDATA%\\larp`.
pub fn bindings_candidates(env_path: Option<PathBuf>, exe_dir: Option<&Path>, local_app_data: Option<&Path>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = env_path.into_iter().collect();
    out.extend(exe_dir.map(|d| d.join("bindings.ini")));
    out.extend(local_app_data.map(|d| d.join("larp").join("bindings.ini")));
    out
}

/// A file read again only when its modification time changes.
pub struct Watched<T> {
    path: Option<PathBuf>,
    seen: Option<SystemTime>,
    pub value: T,
}

impl<T: Default + PartialEq + Copy> Watched<T> {
    pub fn new(path: Option<PathBuf>) -> Self {
        Self { path, seen: None, value: T::default() }
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Reads the file if it changed; true if the value did.
    pub fn refresh(&mut self, parse: impl Fn(&str) -> T) -> bool {
        let Some(path) = &self.path else { return false };
        let modified = std::fs::metadata(path).and_then(|m| m.modified()).ok();
        if modified.is_none() || modified == self.seen {
            return false;
        }
        let Ok(text) = std::fs::read_to_string(path) else { return false };
        self.seen = modified;
        let value = parse(&text);
        let changed = value != self.value;
        self.value = value;
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_file_reads_as_the_defaults() {
        assert_eq!(parse(DEFAULT_INI), Config::default());
        assert_eq!(parse(""), Config::default());
    }

    #[test]
    fn settings_read_and_bad_ones_keep_their_default() {
        let c = parse(
            "enabled = 0\nActivate = L2 # hold\nSensitivity=1\nFastSensitivity = 2\nFastFrom = 0\nFastAt = 180\nVerticalScale = 0.5\n\
             SmoothBelow = 0\nSmoothMs = 50\nSteadyBelow = 0\nInvertX = yes\nInvertY = 1\nYawAxis = roll\nL2Threshold = 0.5\n\
             ToggleButton = ps\nToggleKey = f9\nToggleSound = off\n",
        );
        assert_eq!(
            c,
            Config {
                enabled: false,
                toggle_button: ToggleButton::Ps,
                toggle_key: Some(0x78),
                toggle_sound: false,
                activate: Activate::L2,
                tuning: Tuning {
                    slow_sensitivity: 1.0,
                    fast_sensitivity: 2.0,
                    fast_from: 0.0,
                    fast_at: std::f32::consts::PI,
                    vertical: 0.5,
                    smooth_below: 0.0,
                    smooth_s: 0.05,
                    steady_below: 0.0,
                },
                invert_x: true,
                invert_y: true,
                yaw_axis: YawAxis::Roll,
                l2_threshold: 0.5,
            }
        );
        let c = parse("Sensitivity = fast\nActivate = sometimes\nYawAxis = up\nEnabled = maybe\nFastSensitivity = 99\nToggleKey = F13\nToggleButton = x\n");
        let mut want = Config::default();
        want.tuning.fast_sensitivity = 8.0;
        assert_eq!(c, want);
        assert!(parse("; Enabled = 0\n#Activate = always").enabled);
        assert_eq!(parse("ToggleKey = none\nToggleButton = none").toggle_key, None);
        assert_eq!(parse("ToggleKey = F1").toggle_key, Some(0x70));
    }

    #[test]
    fn the_runners_bindings_give_the_mouse_look() {
        let m = parse_bindings("Sensitivity = 0.135\nNativeAim = 1\nAimSensitivity = 0.003\nInvertY = 1\nLT = Mouse2\n");
        assert_eq!(m, MouseLook { rad_per_count: 0.003, invert_y: true });
        assert_eq!(parse_bindings("AimSensitivity = 0\n"), MouseLook::default());
        assert_eq!(parse_bindings("AimSensitivity = 9\n").rad_per_count, 0.05);
    }

    #[test]
    fn bindings_are_looked_for_in_the_runners_order() {
        let found = bindings_candidates(Some(PathBuf::from("X:/named.ini")), Some(Path::new("X:/runner")), Some(Path::new("X:/local")));
        assert_eq!(
            found,
            vec![
                PathBuf::from("X:/named.ini"),
                PathBuf::from("X:/runner").join("bindings.ini"),
                PathBuf::from("X:/local").join("larp").join("bindings.ini"),
            ]
        );
        assert_eq!(bindings_candidates(None, None, None), Vec::<PathBuf>::new());
    }
}
