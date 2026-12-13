//! The motion sensors and the left trigger in a Sony pad's HID input report.
//!
//! Layouts as in Linux's `drivers/hid/hid-playstation.c` (the report id is
//! byte 0 here):
//! - DualSense / DualSense Edge, USB `0x01`: L2 at 5, gyro at 16, accelerometer
//!   at 22, sensor clock (u32, 1/3 µs) at 28.
//! - DualSense, Bluetooth `0x31`: the same one byte further in. Its short
//!   Bluetooth `0x01` report has no sensors.
//! - DualShock 4, USB `0x01`: L2 at 8, sensor clock (u16, 16/3 µs) at 10, gyro
//!   at 13, accelerometer at 19.
//! - DualShock 4, Bluetooth `0x11`: the same two bytes further in.

const SONY: u16 = 0x054C;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pad {
    DualSense,
    DualShock4,
}

impl Pad {
    /// The pad with this vendor and product id, `None` for anything else.
    pub fn of(vendor: u16, product: u16) -> Option<Pad> {
        match (vendor, product) {
            // DualSense and DualSense Edge.
            (SONY, 0x0CE6 | 0x0DF2) => Some(Pad::DualSense),
            // Both revisions, and the wireless adapter.
            (SONY, 0x05C4 | 0x09CC | 0x0BA0) => Some(Pad::DualShock4),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Pad::DualSense => "DualSense",
            Pad::DualShock4 => "DualShock 4",
        }
    }

    /// The calibration feature report: asking for it switches a pad on
    /// Bluetooth from its short reports to the full ones.
    pub fn full_reports_feature(self) -> u8 {
        match self {
            Pad::DualSense => 0x05,
            Pad::DualShock4 => 0x02,
        }
    }
}

/// One report's sensors, raw.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sample {
    /// Angular rate about the pad's X (right), Y (up, out of the touchpad)
    /// and Z (towards the player) axes.
    pub gyro: [i16; 3],
    /// Proper acceleration along the same axes (lying flat: +Y).
    pub accel: [i16; 3],
    /// The left trigger, 0 to 255.
    pub l2: u8,
    /// The PS button and (DualSense) the microphone mute button: the title has no use for either.
    pub ps: bool,
    pub mute: bool,
    /// Microseconds on the pad's sensor clock; it wraps (see [`Sample::clock_wrap_us`]).
    pub clock_us: u64,
    /// What `clock_us` wraps at.
    pub clock_wrap_us: u64,
}

impl Sample {
    /// Seconds on the pad's clock since `earlier`, if that is a plausible
    /// step between two reports.
    pub fn seconds_since(&self, earlier: &Sample) -> Option<f32> {
        let wrap = self.clock_wrap_us.max(1);
        let us = (self.clock_us + wrap - earlier.clock_us % wrap) % wrap;
        (us > 0 && us <= 50_000).then_some(us as f32 / 1e6)
    }
}

fn le16(report: &[u8], at: usize) -> i16 {
    i16::from_le_bytes([report[at], report[at + 1]])
}

/// The sensors in one input report; `None` for a report without them.
pub fn parse(pad: Pad, report: &[u8], bluetooth: bool) -> Option<Sample> {
    let id = *report.first()?;
    // (L2, the third button byte, gyro, clock, the clock is the DualSense's)
    let (l2, buttons, gyro, clock, wide) = match (pad, id, bluetooth) {
        (Pad::DualSense, 0x01, false) => (5, 10, 16, 28, true),
        (Pad::DualSense, 0x31, true) => (6, 11, 17, 29, true),
        (Pad::DualShock4, 0x01, false) => (8, 7, 13, 10, false),
        (Pad::DualShock4, 0x11, _) => (10, 9, 15, 12, false),
        _ => return None,
    };
    let clock_len = if wide { 4 } else { 2 };
    if report.len() < gyro + 12 || report.len() < clock + clock_len || report.len() <= l2 {
        return None;
    }
    let (clock_us, clock_wrap_us) = if wide {
        let ticks = u32::from_le_bytes([report[clock], report[clock + 1], report[clock + 2], report[clock + 3]]);
        (u64::from(ticks) / 3, (1u64 << 32) / 3)
    } else {
        let ticks = u16::from_le_bytes([report[clock], report[clock + 1]]);
        (u64::from(ticks) * 16 / 3, (1u64 << 16) * 16 / 3)
    };
    Some(Sample {
        gyro: [le16(report, gyro), le16(report, gyro + 2), le16(report, gyro + 4)],
        accel: [le16(report, gyro + 6), le16(report, gyro + 8), le16(report, gyro + 10)],
        l2: report[l2],
        ps: report[buttons] & 0x01 != 0,
        mute: pad == Pad::DualSense && report[buttons] & 0x04 != 0,
        clock_us,
        clock_wrap_us,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(report: &mut [u8], at: usize, values: [i16; 3]) {
        for (i, v) in values.iter().enumerate() {
            report[at + 2 * i..at + 2 * i + 2].copy_from_slice(&v.to_le_bytes());
        }
    }

    #[test]
    fn pads_are_known_by_vendor_and_product() {
        assert_eq!(Pad::of(0x054C, 0x0CE6), Some(Pad::DualSense));
        assert_eq!(Pad::of(0x054C, 0x0DF2), Some(Pad::DualSense));
        assert_eq!(Pad::of(0x054C, 0x09CC), Some(Pad::DualShock4));
        assert_eq!(Pad::of(0x045E, 0x0B13), None);
    }

    #[test]
    fn a_dualsense_reads_on_usb_and_bluetooth() {
        let mut usb = [0u8; 64];
        usb[0] = 0x01;
        usb[5] = 200;
        usb[10] = 0x04;
        put(&mut usb, 16, [10, -20, 30]);
        put(&mut usb, 22, [1, 8192, -3]);
        usb[28..32].copy_from_slice(&3_000_000u32.to_le_bytes());
        let s = parse(Pad::DualSense, &usb, false).expect("a full report");
        assert_eq!((s.gyro, s.accel, s.l2, s.clock_us), ([10, -20, 30], [1, 8192, -3], 200, 1_000_000));
        assert_eq!((s.ps, s.mute), (false, true));

        let mut bt = [0u8; 78];
        bt[0] = 0x31;
        bt[6] = 7;
        bt[11] = 0x01;
        put(&mut bt, 17, [-1, 2, -3]);
        put(&mut bt, 23, [4, 5, 6]);
        let s = parse(Pad::DualSense, &bt, true).expect("a full report");
        assert_eq!((s.gyro, s.accel, s.l2), ([-1, 2, -3], [4, 5, 6], 7));
        assert_eq!((s.ps, s.mute), (true, false));

        // The short Bluetooth report has no sensors, and a USB id is not a Bluetooth one.
        assert_eq!(parse(Pad::DualSense, &[0x01; 10], true), None);
        assert_eq!(parse(Pad::DualSense, &bt, false), None);
        assert_eq!(parse(Pad::DualSense, &usb[..20], false), None);
    }

    #[test]
    fn a_dualshock_4_reads_on_usb_and_bluetooth() {
        let mut usb = [0u8; 64];
        usb[0] = 0x01;
        usb[8] = 99;
        usb[7] = 0x05;
        usb[10..12].copy_from_slice(&300u16.to_le_bytes());
        put(&mut usb, 13, [5, 6, 7]);
        put(&mut usb, 19, [8, 9, 10]);
        let s = parse(Pad::DualShock4, &usb, false).expect("a full report");
        assert_eq!((s.gyro, s.accel, s.l2, s.clock_us), ([5, 6, 7], [8, 9, 10], 99, 1600));
        assert_eq!((s.ps, s.mute), (true, false), "a DualShock 4 has no mute button");

        let mut bt = [0u8; 78];
        bt[0] = 0x11;
        bt[10] = 3;
        put(&mut bt, 15, [1, 1, 2]);
        put(&mut bt, 21, [3, 5, 8]);
        let s = parse(Pad::DualShock4, &bt, true).expect("a full report");
        assert_eq!((s.gyro, s.accel, s.l2), ([1, 1, 2], [3, 5, 8], 3));
        assert_eq!(parse(Pad::DualShock4, &[0x01; 10], true), None);
    }

    #[test]
    fn the_sensor_clock_gives_the_step_and_wraps() {
        let at = |clock_us| Sample { gyro: [0; 3], accel: [0; 3], l2: 0, ps: false, mute: false, clock_us, clock_wrap_us: 1000 };
        assert_eq!(at(504).seconds_since(&at(500)), Some(4e-6));
        assert_eq!(at(2).seconds_since(&at(998)), Some(4e-6));
        assert_eq!(at(500).seconds_since(&at(500)), None);
        let wide = |clock_us| Sample { clock_wrap_us: 1 << 40, ..at(clock_us) };
        assert_eq!(wide(4_000).seconds_since(&wide(0)), Some(0.004));
        assert_eq!(wide(900_000).seconds_since(&wide(0)), None);
    }
}
