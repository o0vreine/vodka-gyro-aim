//! From raw sensor samples to camera turns, and from turns to mouse counts.
//!
//! The player-space yaw (angular rate projected onto gravity) and the sign
//! convention follow larpcity/larp's `gyro.rs` (PR #2759,
//! GPL-3.0-or-later):
//! - `+X` is right: rotation about it pitches up (`+pitch`).
//! - `+Y` is up out of the touchpad: rotation about it yaws left (`+heading`).
//! - `+Z` points at the player.
//! - The accelerometer reads up (against gravity) at rest.

/// Radians per second per count of a Sony pad's gyro at its nominal 2000 °/s range.
pub const GYRO_RAD_S_PER_LSB: f32 = 2000.0 / 32767.0 * std::f32::consts::PI / 180.0;
/// Counts per g of a Sony pad's accelerometer (±4 g range).
const ACCEL_LSB_PER_G: f32 = 8192.0;
/// One step integrates at most this long (a stall must not jump the camera).
pub const MAX_DT_S: f32 = 0.05;
/// Time constant of the gravity estimate.
const GRAVITY_TAU_S: f32 = 0.20;

/// The pad counts as lying still when, for this long, ...
const STILL_WINDOW_S: f32 = 0.5;
/// ... no gyro axis varied by more than this many counts (about 1.2 °/s) ...
const STILL_RANGE_LSB: i32 = 20;
/// ... around a mean within what a zero-rate offset can be (about 12 °/s).
const STILL_MEAN_LSB: f32 = 200.0;

/// Which rotation of the pad turns the camera left and right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum YawAxis {
    /// About the real world's vertical, however the pad is held.
    Player,
    /// About the pad's own up axis (out of the touchpad).
    Yaw,
    /// About the axis pointing at the player (tilting like a steering wheel).
    Roll,
}

/// One pad's sensors over time: its zero-rate offset and where up is.
#[derive(Debug)]
pub struct Processor {
    up: Option<[f32; 3]>,
    bias: [f32; 3],
    calibrated: bool,
    /// The stillness window: time covered, samples, per-axis sum, minimum and maximum.
    window_s: f32,
    samples: u32,
    sum: [i64; 3],
    min: [i16; 3],
    max: [i16; 3],
}

impl Default for Processor {
    fn default() -> Self {
        Self::new()
    }
}

impl Processor {
    pub fn new() -> Self {
        Self {
            up: None,
            bias: [0.0; 3],
            calibrated: false,
            window_s: 0.0,
            samples: 0,
            sum: [0; 3],
            min: [i16::MAX; 3],
            max: [i16::MIN; 3],
        }
    }

    /// The zero-rate offset in raw counts, and whether the pad has lain still long enough to measure it.
    pub fn bias(&self) -> ([f32; 3], bool) {
        (self.bias, self.calibrated)
    }

    /// The unit vector pointing up, in the pad's axes.
    pub fn up(&self) -> Option<[f32; 3]> {
        self.up
    }

    fn restart_window(&mut self) {
        self.window_s = 0.0;
        self.samples = 0;
        self.sum = [0; 3];
        self.min = [i16::MAX; 3];
        self.max = [i16::MIN; 3];
    }

    /// Measures the zero-rate offset while the pad lies still.
    fn watch_stillness(&mut self, gyro: [i16; 3], dt: f32) {
        for axis in 0..3 {
            self.sum[axis] += i64::from(gyro[axis]);
            self.min[axis] = self.min[axis].min(gyro[axis]);
            self.max[axis] = self.max[axis].max(gyro[axis]);
        }
        self.samples += 1;
        self.window_s += dt;
        if (0..3).any(|a| i32::from(self.max[a]) - i32::from(self.min[a]) > STILL_RANGE_LSB) {
            self.restart_window();
            return;
        }
        if self.window_s < STILL_WINDOW_S {
            return;
        }
        let mean = self.sum.map(|s| s as f32 / self.samples as f32);
        if mean.iter().all(|m| m.abs() <= STILL_MEAN_LSB) {
            self.bias = mean;
            self.calibrated = true;
        }
        self.restart_window();
    }

    fn update_gravity(&mut self, accel: [i16; 3], dt: f32) {
        let a = accel.map(|v| f32::from(v) / ACCEL_LSB_PER_G);
        let mag = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
        // Only near 1 g: a shake says nothing about where up is.
        if !(0.5..=1.5).contains(&mag) {
            return;
        }
        let sample = a.map(|v| v / mag);
        self.up = Some(match self.up {
            None => sample,
            Some(prev) => {
                let alpha = 1.0 - (-dt / GRAVITY_TAU_S).exp();
                let blended = [0, 1, 2].map(|i| prev[i] + (sample[i] - prev[i]) * alpha);
                let len = (blended[0] * blended[0] + blended[1] * blended[1] + blended[2] * blended[2]).sqrt();
                if len > 1e-4 { blended.map(|v| v / len) } else { prev }
            }
        });
    }

    /// Takes one sample covering `dt_s` seconds; returns the turning rates
    /// in rad/s with the offset taken out: `(yaw, pitch)`, left and up
    /// positive. `(0, 0)` for a step that is not one.
    pub fn rates(&mut self, gyro: [i16; 3], accel: [i16; 3], dt_s: f32, yaw_axis: YawAxis) -> (f32, f32) {
        if !dt_s.is_finite() || dt_s <= 0.0 {
            return (0.0, 0.0);
        }
        let dt = dt_s.min(MAX_DT_S);
        self.watch_stillness(gyro, dt);
        self.update_gravity(accel, dt);
        let rate = [0, 1, 2].map(|i| (f32::from(gyro[i]) - self.bias[i]) * GYRO_RAD_S_PER_LSB);
        let yaw = match (yaw_axis, self.up) {
            (YawAxis::Player, Some(up)) => rate[0] * up[0] + rate[1] * up[1] + rate[2] * up[2],
            (YawAxis::Player | YawAxis::Yaw, _) => rate[1],
            (YawAxis::Roll, _) => rate[2],
        };
        (yaw, rate[0])
    }
}

/// How turning rates become camera turns. Speeds in rad/s.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tuning {
    /// Camera turn per controller turn for slow, precise movement ...
    pub slow_sensitivity: f32,
    /// ... and for fast movement, ...
    pub fast_sensitivity: f32,
    /// ... blending from the slow one at this speed to the fast one at that.
    pub fast_from: f32,
    pub fast_at: f32,
    /// Up and down relative to left and right.
    pub vertical: f32,
    /// Below this speed movement is averaged over `smooth_s` (a shaking
    /// hand); at it and above, not at all. Half of it and below: fully.
    pub smooth_below: f32,
    pub smooth_s: f32,
    /// Below this speed movement is scaled down in proportion (a hand
    /// holding still stays still, a slow turn still turns).
    pub steady_below: f32,
}

impl Tuning {
    /// One to one, nothing shaped.
    pub const PLAIN: Tuning = Tuning {
        slow_sensitivity: 1.0,
        fast_sensitivity: 1.0,
        fast_from: 0.0,
        fast_at: 0.0,
        vertical: 1.0,
        smooth_below: 0.0,
        smooth_s: 0.0,
        steady_below: 0.0,
    };
}

/// Shapes turning rates into camera turns (the tiered smoothing and the
/// "tightening" of JoyShockMapper / GyroWiki).
#[derive(Debug, Default)]
pub struct Shaper {
    /// The slow part of recent samples: `(yaw, pitch, seconds)`.
    recent: std::collections::VecDeque<(f32, f32, f32)>,
}

impl Shaper {
    pub fn clear(&mut self) {
        self.recent.clear();
    }

    /// The camera's turn in radians, `(heading, pitch)`, for `dt` seconds at
    /// the rates `(yaw, pitch)`.
    pub fn turn(&mut self, (yaw, pitch): (f32, f32), dt_s: f32, t: &Tuning) -> (f32, f32) {
        if !(dt_s.is_finite() && dt_s > 0.0 && yaw.is_finite() && pitch.is_finite()) {
            return (0.0, 0.0);
        }
        let dt = dt_s.min(MAX_DT_S);
        let speed = yaw.hypot(pitch);
        // Tiered smoothing: the share of the movement that is fast goes
        // straight through, the rest through a moving average.
        let direct = if t.smooth_below > 0.0 && t.smooth_s > 0.0 {
            ((speed - t.smooth_below / 2.0) / (t.smooth_below / 2.0)).clamp(0.0, 1.0)
        } else {
            1.0
        };
        self.recent.push_back((yaw * (1.0 - direct), pitch * (1.0 - direct), dt));
        let mut covered: f32 = self.recent.iter().map(|s| s.2).sum();
        while self.recent.len() > 1 && covered - self.recent[0].2 >= t.smooth_s {
            covered -= self.recent[0].2;
            self.recent.pop_front();
        }
        let (sum_yaw, sum_pitch) = self.recent.iter().fold((0.0, 0.0), |a, s| (a.0 + s.0 * s.2, a.1 + s.1 * s.2));
        let (mut yaw, mut pitch) = (yaw * direct + sum_yaw / covered, pitch * direct + sum_pitch / covered);
        // Tightening.
        let shaped = yaw.hypot(pitch);
        if shaped < t.steady_below {
            let scale = shaped / t.steady_below;
            yaw *= scale;
            pitch *= scale;
        }
        // Slow movement precise, fast movement far.
        let blend = if t.fast_at > t.fast_from { ((speed - t.fast_from) / (t.fast_at - t.fast_from)).clamp(0.0, 1.0) } else { 1.0 };
        let sensitivity = t.slow_sensitivity + (t.fast_sensitivity - t.slow_sensitivity) * blend;
        (yaw * sensitivity * dt, pitch * sensitivity * t.vertical * dt)
    }
}

/// Camera turns as whole mouse counts, the fractions carried over.
#[derive(Debug, Default)]
pub struct Counts {
    rest: [f32; 2],
}

impl Counts {
    pub fn clear(&mut self) {
        self.rest = [0.0; 2];
    }

    /// The mouse counts `(right, down)` that turn the camera by `heading`
    /// and `pitch` radians (left and up positive) in a title whose look
    /// turns `rad_per_count` per count; `mouse_inverted`: its up and down
    /// are swapped.
    pub fn take(&mut self, heading: f32, pitch: f32, rad_per_count: f32, mouse_inverted: bool) -> (i32, i32) {
        if !(rad_per_count.is_finite() && rad_per_count > 0.0) || !heading.is_finite() || !pitch.is_finite() {
            return (0, 0);
        }
        let x = -heading / rad_per_count + self.rest[0];
        let y = if mouse_inverted { pitch } else { -pitch } / rad_per_count + self.rest[1];
        let whole = [x.round().clamp(-4096.0, 4096.0), y.round().clamp(-4096.0, 4096.0)];
        self.rest = [(x - whole[0]).clamp(-1.0, 1.0), (y - whole[1]).clamp(-1.0, 1.0)];
        (whole[0] as i32, whole[1] as i32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FLAT: [i16; 3] = [0, 8192, 0];
    /// Held upright, the touchpad facing the player.
    const UPRIGHT: [i16; 3] = [0, 0, 8192];

    /// A rate in rad/s as raw counts.
    fn lsb(rad_s: f32) -> i16 {
        (rad_s / GYRO_RAD_S_PER_LSB).round() as i16
    }

    fn near(got: f32, want: f32) -> bool {
        (got - want).abs() <= want.abs() * 0.01 + 1e-6
    }

    #[test]
    fn turning_about_the_pads_up_axis_while_flat_turns_left() {
        let (yaw, pitch) = Processor::new().rates([0, lsb(1.0), 0], FLAT, 0.01, YawAxis::Player);
        assert!(near(yaw, 1.0), "{yaw}");
        assert_eq!(pitch, 0.0);
    }

    #[test]
    fn player_space_yaw_follows_gravity_when_the_pad_is_upright() {
        let (yaw, _) = Processor::new().rates([0, 0, lsb(1.0)], UPRIGHT, 0.01, YawAxis::Player);
        assert!(near(yaw, 1.0), "about the world's up, {yaw}");
        let (yaw, _) = Processor::new().rates([0, lsb(1.0), 0], UPRIGHT, 0.01, YawAxis::Player);
        assert_eq!(yaw, 0.0, "a roll about the line of sight does not turn");
        let (yaw, _) = Processor::new().rates([0, lsb(1.0), 0], UPRIGHT, 0.01, YawAxis::Yaw);
        assert!(near(yaw, 1.0), "the pad's own axis when asked for, {yaw}");
        let (yaw, _) = Processor::new().rates([0, 0, lsb(-1.0)], FLAT, 0.01, YawAxis::Roll);
        assert!(near(yaw, -1.0), "{yaw}");
    }

    #[test]
    fn rotation_about_the_right_axis_pitches_up() {
        let (yaw, pitch) = Processor::new().rates([lsb(1.0), 0, 0], FLAT, 0.01, YawAxis::Player);
        assert_eq!(yaw, 0.0);
        assert!(near(pitch, 1.0), "{pitch}");
    }

    #[test]
    fn bad_steps_do_nothing() {
        let mut p = Processor::new();
        assert_eq!(p.rates([0, lsb(1.0), 0], FLAT, 0.0, YawAxis::Player), (0.0, 0.0));
        assert_eq!(p.rates([0, lsb(1.0), 0], FLAT, f32::NAN, YawAxis::Player), (0.0, 0.0));
        let mut s = Shaper::default();
        assert_eq!(s.turn((1.0, 1.0), 0.0, &Tuning::PLAIN), (0.0, 0.0));
        assert_eq!(s.turn((f32::NAN, 1.0), 0.01, &Tuning::PLAIN), (0.0, 0.0));
        // A stall integrates as 50 ms, not as its length.
        let (h, _) = s.turn((1.0, 0.0), 2.0, &Tuning::PLAIN);
        assert!(near(h, 0.05), "{h}");
    }

    #[test]
    fn a_pad_lying_still_has_its_offset_measured_and_taken_out() {
        let mut p = Processor::new();
        // An offset of about 3 °/s with a count of noise, for 0.6 s at 250 Hz.
        for i in 0..150 {
            p.rates([50 + (i % 2), -30, 12 - (i % 3)], FLAT, 0.004, YawAxis::Player);
        }
        let (bias, calibrated) = p.bias();
        assert!(calibrated);
        assert!((bias[0] - 50.5).abs() < 0.6 && (bias[1] + 30.0).abs() < 0.1 && (bias[2] - 11.0).abs() < 0.6, "{bias:?}");
        let (yaw, pitch) = p.rates([50, -30, 11], FLAT, 0.004, YawAxis::Player);
        assert!(yaw.abs() < 0.001 && pitch.abs() < 0.001, "{yaw} {pitch}");
        // A real turn on top of the offset comes through as the turn alone.
        let (yaw, _) = p.rates([50, -30 + lsb(1.0), 11], FLAT, 0.01, YawAxis::Player);
        assert!(near(yaw, 1.0), "{yaw}");
    }

    #[test]
    fn a_moving_pad_is_not_taken_for_its_offset() {
        let mut p = Processor::new();
        for i in 0..400 {
            p.rates([0, 300 + (i % 40) * 3, 0], FLAT, 0.004, YawAxis::Player);
        }
        assert!(!p.bias().1, "a turn that varies");
        let mut p = Processor::new();
        for _ in 0..400 {
            p.rates([0, 3000, 0], FLAT, 0.004, YawAxis::Player);
        }
        assert!(!p.bias().1, "a steady turn too fast to be an offset");
    }

    #[test]
    fn plain_tuning_turns_one_to_one() {
        let mut s = Shaper::default();
        let (h, p) = s.turn((1.0, -0.5), 0.01, &Tuning::PLAIN);
        assert!(near(h, 0.01) && near(p, -0.005), "{h} {p}");
    }

    #[test]
    fn slow_movement_is_precise_and_fast_movement_goes_far() {
        let t = Tuning { slow_sensitivity: 1.0, fast_sensitivity: 3.0, fast_from: 0.2, fast_at: 1.2, vertical: 0.5, ..Tuning::PLAIN };
        let turn = |rates| Shaper::default().turn(rates, 0.01, &t);
        assert!(near(turn((0.1, 0.0)).0, 0.001), "slow: 1x");
        assert!(near(turn((0.7, 0.0)).0, 0.014), "halfway: 2x");
        assert!(near(turn((2.0, 0.0)).0, 0.06), "fast: 3x");
        assert!(near(turn((0.0, 0.1)).1, 0.0005), "vertical at half");
    }

    #[test]
    fn a_shaking_hand_is_smoothed_and_a_real_turn_is_not() {
        let t = Tuning { smooth_below: 0.1, smooth_s: 0.1, ..Tuning::PLAIN };
        // A tremor of ±0.04 rad/s around a slow turn of 0.01 rad/s, at 250 Hz.
        let mut s = Shaper::default();
        let mut steps = Vec::new();
        for i in 0..250 {
            let shake = if i % 2 == 0 { 0.04 } else { -0.04 };
            steps.push(s.turn((0.01 + shake, 0.0), 0.004, &t).0);
        }
        let settled = &steps[50..];
        let total: f32 = settled.iter().sum();
        assert!(near(total, 0.01 * 0.004 * 200.0), "the slow turn is all there: {total}");
        let widest = settled.iter().fold(0.0f32, |m, v| m.max((v - 0.00004).abs()));
        assert!(widest < 0.00002, "and the shake is not (unsmoothed it is 0.00016): {widest}");
        // At and above the threshold nothing is held back.
        let mut s = Shaper::default();
        assert!(near(s.turn((0.5, 0.0), 0.004, &t).0, 0.002));
    }

    #[test]
    fn a_hand_holding_still_stays_still_but_a_slow_turn_still_turns() {
        let t = Tuning { steady_below: 0.02, ..Tuning::PLAIN };
        let turn = |rate| Shaper::default().turn((rate, 0.0), 0.01, &t).0;
        assert!(near(turn(0.002), 0.002 * 0.1 * 0.01), "a tenth of the threshold: a tenth of the movement");
        assert!(near(turn(0.01), 0.01 * 0.5 * 0.01));
        assert!(near(turn(0.02), 0.0002), "at the threshold: all of it");
        assert!(turn(0.001) > 0.0, "never a dead zone");
    }

    #[test]
    fn turns_become_mouse_counts_with_the_fraction_carried() {
        let mut c = Counts::default();
        // 0.0015 rad per count: a left turn of 0.003 rad is two counts left.
        assert_eq!(c.take(0.003, 0.0, 0.0015, false), (-2, 0));
        // Up is a negative (upward) mouse count, unless the title inverts it.
        assert_eq!(c.take(0.0, 0.003, 0.0015, false), (0, -2));
        assert_eq!(c.take(0.0, 0.003, 0.0015, true), (0, 2));
        // A third of a count three times over is one count.
        let mut c = Counts::default();
        let moved: i32 = (0..3).map(|_| c.take(-0.0005, 0.0, 0.0015, false).0).sum();
        assert_eq!(moved, 1);
        assert_eq!(c.take(1.0, 1.0, 0.0, false), (0, 0));
        assert_eq!(c.take(f32::NAN, 0.0, 0.0015, false), (0, 0));
    }
}
