//! A Sony pad's HID input reports, read through a handle of our own beside
//! the runner's (HID hands every open handle every report).

use std::ffi::c_void;

use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    DIGCF_DEVICEINTERFACE, DIGCF_PRESENT, SP_DEVICE_INTERFACE_DATA, SP_DEVICE_INTERFACE_DETAIL_DATA_W,
    SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW, SetupDiGetDeviceInterfaceDetailW,
};
use windows_sys::Win32::Devices::HumanInterfaceDevice::{
    HIDD_ATTRIBUTES, HIDP_CAPS, HidD_FreePreparsedData, HidD_GetAttributes, HidD_GetFeature, HidD_GetHidGuid,
    HidD_GetPreparsedData, HidP_GetCaps,
};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_IO_PENDING, GENERIC_READ, GENERIC_WRITE, GetLastError, HANDLE, INVALID_HANDLE_VALUE, WAIT_TIMEOUT,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING, ReadFile,
};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, GetOverlappedResultEx, OVERLAPPED};
use windows_sys::Win32::System::Threading::CreateEventW;

use crate::report::Pad;

/// `HIDP_STATUS_SUCCESS`.
const HIDP_OK: i32 = 0x0011_0000;

/// An open pad.
pub struct Device {
    handle: HANDLE,
    event: HANDLE,
    pub pad: Pad,
    pub bluetooth: bool,
    input: Vec<u8>,
}

// SAFETY: the handles are used by one thread at a time.
unsafe impl Send for Device {}

pub enum Read<'a> {
    Report(&'a [u8]),
    /// Nothing within the wait: the pad is idle or asleep.
    Quiet,
    /// The pad is gone.
    Gone,
}

/// The device paths of every present HID interface.
fn hid_paths() -> Vec<Vec<u16>> {
    let mut paths = Vec::new();
    // SAFETY: plain SetupAPI enumeration over buffers of the sizes it asks for.
    unsafe {
        let mut guid = std::mem::zeroed();
        HidD_GetHidGuid(&mut guid);
        let set = SetupDiGetClassDevsW(&guid, std::ptr::null(), std::ptr::null_mut(), DIGCF_PRESENT | DIGCF_DEVICEINTERFACE);
        if set as isize == -1 {
            return paths;
        }
        for index in 0.. {
            let mut interface: SP_DEVICE_INTERFACE_DATA = std::mem::zeroed();
            interface.cbSize = size_of::<SP_DEVICE_INTERFACE_DATA>() as u32;
            if SetupDiEnumDeviceInterfaces(set, std::ptr::null(), &guid, index, &mut interface) == 0 {
                break;
            }
            let mut needed = 0u32;
            SetupDiGetDeviceInterfaceDetailW(set, &interface, std::ptr::null_mut(), 0, &mut needed, std::ptr::null_mut());
            if needed < 8 {
                continue;
            }
            // u32-aligned storage for the detail: `cbSize`, then the path.
            let mut buffer = vec![0u32; (needed as usize).div_ceil(4)];
            let detail = buffer.as_mut_ptr().cast::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>();
            (*detail).cbSize = size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
            if SetupDiGetDeviceInterfaceDetailW(set, &interface, detail, needed, std::ptr::null_mut(), std::ptr::null_mut()) == 0 {
                continue;
            }
            let chars = buffer.as_ptr().cast::<u16>().add(2);
            let max = (needed as usize - 4) / 2;
            let len = (0..max).take_while(|&i| *chars.add(i) != 0).count();
            let mut path = std::slice::from_raw_parts(chars, len).to_vec();
            path.push(0);
            paths.push(path);
        }
        SetupDiDestroyDeviceInfoList(set);
    }
    paths
}

/// Over Bluetooth, by the path of a Bluetooth HID device (its service's id).
fn is_bluetooth(path: &[u16]) -> bool {
    let path = String::from_utf16_lossy(path).to_ascii_lowercase();
    path.contains("{00001124-0000-1000-8000-00805f9b34fb}") || path.contains("bthenum")
}

fn open(path: &[u16]) -> Option<Device> {
    // SAFETY: `path` is NUL-terminated; the buffers are as large as stated.
    unsafe {
        let share = FILE_SHARE_READ | FILE_SHARE_WRITE;
        let mut handle = INVALID_HANDLE_VALUE;
        // Asking for the feature report may need write access; reading does not.
        for access in [GENERIC_READ | GENERIC_WRITE, GENERIC_READ] {
            handle = CreateFileW(path.as_ptr(), access, share, std::ptr::null(), OPEN_EXISTING, FILE_FLAG_OVERLAPPED, std::ptr::null_mut());
            if handle != INVALID_HANDLE_VALUE {
                break;
            }
        }
        if handle == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut attributes: HIDD_ATTRIBUTES = std::mem::zeroed();
        attributes.Size = size_of::<HIDD_ATTRIBUTES>() as u32;
        let pad = if HidD_GetAttributes(handle, &mut attributes) {
            Pad::of(attributes.VendorID, attributes.ProductID)
        } else {
            None
        };
        let mut caps: HIDP_CAPS = std::mem::zeroed();
        let mut parsed = 0;
        let got_caps = HidD_GetPreparsedData(handle, &mut parsed) && {
            let ok = HidP_GetCaps(parsed, &mut caps) == HIDP_OK;
            HidD_FreePreparsedData(parsed);
            ok
        };
        let (Some(pad), true) = (pad, got_caps) else {
            CloseHandle(handle);
            return None;
        };
        let bluetooth = is_bluetooth(path);
        if bluetooth && caps.FeatureReportByteLength > 0 {
            // Switches the pad from its short reports to the full ones.
            let mut feature = vec![0u8; usize::from(caps.FeatureReportByteLength).max(64)];
            feature[0] = pad.full_reports_feature();
            HidD_GetFeature(handle, feature.as_mut_ptr().cast::<c_void>(), feature.len() as u32);
        }
        let event = CreateEventW(std::ptr::null(), 1, 0, std::ptr::null());
        if event.is_null() {
            CloseHandle(handle);
            return None;
        }
        Some(Device { handle, event, pad, bluetooth, input: vec![0; usize::from(caps.InputReportByteLength).max(64)] })
    }
}

/// The first Sony pad present, opened.
pub fn open_first() -> Option<Device> {
    hid_paths().iter().find_map(|path| open(path))
}

impl Device {
    /// The next input report, waiting at most `wait_ms`.
    pub fn read(&mut self, wait_ms: u32) -> Read<'_> {
        // SAFETY: the buffer and `overlapped` outlive the read: every way out waits for it to end.
        unsafe {
            let mut overlapped: OVERLAPPED = std::mem::zeroed();
            overlapped.hEvent = self.event;
            let mut got = 0u32;
            let started = ReadFile(self.handle, self.input.as_mut_ptr(), self.input.len() as u32, std::ptr::null_mut(), &mut overlapped);
            if started == 0 && GetLastError() != ERROR_IO_PENDING {
                return Read::Gone;
            }
            if GetOverlappedResultEx(self.handle, &overlapped, &mut got, wait_ms, 0) == 0 {
                let quiet = GetLastError() == WAIT_TIMEOUT;
                CancelIoEx(self.handle, &overlapped);
                GetOverlappedResult(self.handle, &overlapped, &mut got, 1);
                return if quiet { Read::Quiet } else { Read::Gone };
            }
            if got == 0 {
                return Read::Gone;
            }
            Read::Report(&self.input[..got as usize])
        }
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        // SAFETY: ours, and nothing uses them any more.
        unsafe {
            CloseHandle(self.event);
            CloseHandle(self.handle);
        }
    }
}
