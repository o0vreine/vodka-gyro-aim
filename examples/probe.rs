//! Reads the connected pad's motion sensors for a few seconds and prints
//! what the mod would make of them. Sends no input.
//!
//! `cargo run --release --example probe [seconds]`

use std::time::{Duration, Instant};

use GyroAim::config::Config;
use GyroAim::motion::{GYRO_RAD_S_PER_LSB, Processor, Shaper, YawAxis};
use GyroAim::{hid, report};

fn main() {
    let seconds: f32 = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(2.0);
    let Some(mut device) = hid::open_first() else {
        println!("no DualSense or DualShock 4 found");
        return;
    };
    let (pad, bluetooth) = (device.pad, device.bluetooth);
    println!("{} over {}", pad.name(), if bluetooth { "Bluetooth" } else { "USB" });
    let mut processor = Processor::new();
    let mut shaper = Shaper::default();
    let tuning = Config::default().tuning;
    let mut buttons = (false, false);
    let (mut reports, mut samples, mut quiet) = (0u32, 0u32, 0u32);
    let (mut gyro_sum, mut accel_sum) = ([0i64; 3], [0i64; 3]);
    let (mut clock_s, mut turned) = (0.0f32, (0.0f32, 0.0f32));
    let mut last: Option<report::Sample> = None;
    let mut l2 = (u8::MAX, 0u8);
    let mut ids = std::collections::BTreeMap::<(u8, usize), u32>::new();
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs_f32(seconds) {
        let bytes = match device.read(500) {
            hid::Read::Gone => {
                println!("the pad went away");
                break;
            }
            hid::Read::Quiet => {
                quiet += 1;
                continue;
            }
            hid::Read::Report(bytes) => bytes,
        };
        reports += 1;
        *ids.entry((bytes[0], bytes.len())).or_default() += 1;
        let Some(sample) = report::parse(pad, bytes, bluetooth) else { continue };
        samples += 1;
        for axis in 0..3 {
            gyro_sum[axis] += i64::from(sample.gyro[axis]);
            accel_sum[axis] += i64::from(sample.accel[axis]);
        }
        l2 = (l2.0.min(sample.l2), l2.1.max(sample.l2));
        buttons = (buttons.0 || sample.ps, buttons.1 || sample.mute);
        if let Some(dt) = last.and_then(|before| sample.seconds_since(&before)) {
            clock_s += dt;
            let rates = processor.rates(sample.gyro, sample.accel, dt, YawAxis::Player);
            let (h, p) = shaper.turn(rates, dt, &tuning);
            turned = (turned.0 + h, turned.1 + p);
        }
        last = Some(sample);
    }
    let took = start.elapsed().as_secs_f32();
    println!("{reports} reports in {took:.2} s ({:.0} Hz), {samples} with sensors, {quiet} quiet waits", reports as f32 / took);
    println!("report (id, length): count = {ids:?}");
    if samples == 0 {
        return;
    }
    let mean = |sum: [i64; 3]| sum.map(|s| s as f32 / samples as f32);
    let (gyro, accel) = (mean(gyro_sum), mean(accel_sum));
    let g = (accel[0] * accel[0] + accel[1] * accel[1] + accel[2] * accel[2]).sqrt() / 8192.0;
    println!("gyro mean (counts):  {gyro:.1?}  = {:.2?} deg/s", gyro.map(|v| (v * GYRO_RAD_S_PER_LSB).to_degrees()));
    println!("accel mean (counts): {accel:.0?}  |a| = {g:.3} g");
    println!("pad clock covered {clock_s:.2} s of {took:.2} s");
    println!("L2 range: {}..{}; PS pressed: {}, mute pressed: {}", l2.0, l2.1, buttons.0, buttons.1);
    let (bias, calibrated) = processor.bias();
    println!("offset measured: {calibrated} {bias:.1?}");
    println!("up vector: {:.3?}", processor.up());
    println!("camera would have turned (default tuning): heading {:.3} deg, pitch {:.3} deg", turned.0.to_degrees(), turned.1.to_degrees());
}
