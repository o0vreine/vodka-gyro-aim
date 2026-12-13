//! Checks the one thing the mod relies on Windows for: relative mouse moves
//! sent with `SendInput` arrive as raw input (`WM_INPUT`) with their counts
//! unchanged. A thread of its own takes the raw input as the runner's does.
//! Moves the pointer a few counts and back.
//!
//! It also shows why the mod sends one event per report: single counts sent
//! one after another are merged on the way (and each call costs ~0.2 ms).
//!
//! `cargo run --release --example inject_check`

use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::time::{Duration, Instant};

use windows_sys::Win32::UI::Input::KeyboardAndMouse::{INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_MOVE, MOUSEINPUT, SendInput};
use windows_sys::Win32::UI::Input::{
    GetRawInputData, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER, RID_INPUT, RIDEV_INPUTSINK, RIM_TYPEMOUSE,
    RegisterRawInputDevices,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, GetMessageW, HWND_MESSAGE, MSG, WM_INPUT};

static READY: AtomicBool = AtomicBool::new(false);
static INJECTED: AtomicI32 = AtomicI32::new(0);
static LARGEST: AtomicI32 = AtomicI32::new(0);
static SUM_X: AtomicI32 = AtomicI32::new(0);
static SUM_Y: AtomicI32 = AtomicI32::new(0);

fn event((dx, dy): (i32, i32)) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 { mi: MOUSEINPUT { dx, dy, mouseData: 0, dwFlags: MOUSEEVENTF_MOVE, time: 0, dwExtraInfo: 0 } },
    }
}

fn listen() {
    unsafe {
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        let window = CreateWindowExW(0, class.as_ptr(), std::ptr::null(), 0, 0, 0, 0, 0, HWND_MESSAGE, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null());
        let device = RAWINPUTDEVICE { usUsagePage: 1, usUsage: 2, dwFlags: RIDEV_INPUTSINK, hwndTarget: window };
        assert!(!window.is_null() && RegisterRawInputDevices(&device, 1, size_of::<RAWINPUTDEVICE>() as u32) != 0);
        READY.store(true, Ordering::Release);
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            if msg.message != WM_INPUT {
                continue;
            }
            let mut buf = [0u64; 8];
            let mut size = size_of_val(&buf) as u32;
            if GetRawInputData(msg.lParam as HRAWINPUT, RID_INPUT, buf.as_mut_ptr().cast(), &mut size, size_of::<RAWINPUTHEADER>() as u32) == u32::MAX {
                continue;
            }
            let raw = &*(buf.as_ptr() as *const RAWINPUT);
            // A real mouse has a device handle; injected input has none.
            if raw.header.dwType == RIM_TYPEMOUSE && raw.header.hDevice.is_null() {
                let (x, y) = (raw.data.mouse.lLastX, raw.data.mouse.lLastY);
                INJECTED.fetch_add(1, Ordering::Relaxed);
                LARGEST.fetch_max(x.abs() + y.abs(), Ordering::Relaxed);
                SUM_X.fetch_add(x, Ordering::Relaxed);
                SUM_Y.fetch_add(y, Ordering::Relaxed);
            }
        }
    }
}

fn trial(name: &str, dx: i32, dy: i32, send: impl Fn(&[INPUT])) {
    for slot in [&INJECTED, &LARGEST, &SUM_X, &SUM_Y] {
        slot.store(0, Ordering::Relaxed);
    }
    let n = dx.abs().max(dy.abs());
    let part = |d: i32, i: i32| d * i / n - d * (i - 1) / n;
    let events: Vec<INPUT> = (1..=n).map(|i| event((part(dx, i), part(dy, i)))).collect();
    let start = Instant::now();
    send(&events);
    let took = start.elapsed();
    std::thread::sleep(Duration::from_millis(300));
    println!(
        "{name}: sent {} events in {took:?}; {} packets, sum ({}, {}) expected ({dx}, {dy}), largest packet {} count(s)",
        events.len(),
        INJECTED.load(Ordering::Relaxed),
        SUM_X.load(Ordering::Relaxed),
        SUM_Y.load(Ordering::Relaxed),
        LARGEST.load(Ordering::Relaxed),
    );
}

fn main() {
    std::thread::spawn(listen);
    while !READY.load(Ordering::Acquire) {
        std::thread::sleep(Duration::from_millis(5));
    }
    let one = |e: &INPUT| unsafe {
        SendInput(1, e, size_of::<INPUT>() as i32);
    };
    for (dx, dy) in [(40, -12), (-40, 12)] {
        trial("one call, single counts ", dx, dy, |events| unsafe {
            SendInput(events.len() as u32, events.as_ptr(), size_of::<INPUT>() as i32);
        });
    }
    for (dx, dy) in [(40, -12), (-40, 12)] {
        trial("a call per single count ", dx, dy, |events| events.iter().for_each(one));
    }
    for (dx, dy) in [(40, -12), (-40, 12)] {
        trial("one event, all counts   ", dx, dy, |_| one(&event((dx, dy))));
    }
}
