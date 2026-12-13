//! The title's state, read from its mapped image (Xbox Series build 1.0.2.1).
//!
//! Every read goes through `ReadProcessMemory` on our own process, so a
//! pointer that went stale reads as "no" and never faults.
//!
//! Addresses: the reticle model and its fields are larpcity/larp's (PR #2759,
//! `ReticleDataModel::Update` at `0x140bbb140`); the pause flags are VODKA's
//! `mouselook.rs` (from Darner). Both GPL-3.0-or-later.

use std::ffi::c_void;

use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
use windows_sys::Win32::System::ProcessStatus::{EnumProcessModules, GetModuleBaseNameW};
use windows_sys::Win32::System::Threading::GetCurrentProcess;

/// `TimeDateStamp` of `game_scarlett_master.exe` 1.0.2.1.
pub const BUILD: u32 = 1_794_606_036;
/// What runners name the title's mapped image.
const IMAGE_PREFIXES: [&str; 3] = ["larp-image-", "victory-image-", "darner-image-"];

/// The global holding the `ReticleDataModel*`.
const RETICLE_DATA_MODEL: usize = 0x074f_8aa8;
/// Its "is aiming" flag (a byte) and reticle type (a `joaat` hash).
const RETICLE_IS_AIMING_AT: usize = 0x71;
const RETICLE_TYPE_HASH_AT: usize = 0x38;
/// `joaat("sniper")`: the scope stays up through a bolt cycle or reload.
const SNIPER_RETICLE_HASH: u32 = 0x9463_8209;

const UI_FRONTEND_ACTIVE: usize = 0x0984_8c01;
const USER_PAUSE: usize = 0x0abb_e2e0;
const MENU_PAUSE: usize = 0x0abb_e2e1;

fn read<const N: usize>(at: usize) -> Option<[u8; N]> {
    let mut out = [0u8; N];
    let mut got = 0usize;
    // SAFETY: reads our own process into a buffer of `N` bytes; a bad address fails the call.
    let ok = unsafe { ReadProcessMemory(GetCurrentProcess(), at as *const c_void, out.as_mut_ptr().cast(), N, &mut got) };
    (ok != 0 && got == N).then_some(out)
}

/// The title's mapped image: the largest module a runner named as one.
pub fn find_image() -> Option<usize> {
    let mut best: Option<(usize, u32)> = None;
    // SAFETY: plain queries on our own process; the image headers are read through `read`.
    unsafe {
        let process = GetCurrentProcess();
        let mut modules = [std::ptr::null_mut(); 1024];
        let mut needed = 0u32;
        if EnumProcessModules(process, modules.as_mut_ptr(), size_of_val(&modules) as u32, &mut needed) == 0 {
            return None;
        }
        let count = (needed as usize / size_of::<*mut c_void>()).min(modules.len());
        for &module in &modules[..count] {
            let mut name = [0u16; 260];
            let n = GetModuleBaseNameW(process, module, name.as_mut_ptr(), name.len() as u32) as usize;
            let name = String::from_utf16_lossy(&name[..n]).to_ascii_lowercase();
            if !IMAGE_PREFIXES.iter().any(|p| name.starts_with(p)) {
                continue;
            }
            let base = module as usize;
            let Some(pe) = read::<4>(base + 0x3c).map(|b| base + u32::from_le_bytes(b) as usize) else { continue };
            let Some(size) = read::<4>(pe + 24 + 56).map(u32::from_le_bytes) else { continue }; // SizeOfImage
            if best.is_none_or(|(_, s)| size > s) {
                best = Some((base, size));
            }
        }
    }
    best.filter(|&(_, size)| size >= 64 << 20).map(|(base, _)| base)
}

pub fn build_of(base: usize) -> Option<u32> {
    let pe = base + u32::from_le_bytes(read::<4>(base + 0x3c)?) as usize;
    read::<4>(pe + 8).map(u32::from_le_bytes) // TimeDateStamp
}

/// The player is aiming and the game is running (not paused, not in the
/// frontend). `base`: the image of [`BUILD`].
pub fn aiming(base: usize) -> bool {
    let flag = |rva: usize| read::<1>(base + rva).is_some_and(|b| b[0] != 0);
    if flag(UI_FRONTEND_ACTIVE) || flag(USER_PAUSE) || flag(MENU_PAUSE) {
        return false;
    }
    let Some(model) = read::<8>(base + RETICLE_DATA_MODEL).map(u64::from_le_bytes) else { return false };
    if model < 0x1_0000 || model >> 47 != 0 {
        return false;
    }
    let model = model as usize;
    read::<1>(model + RETICLE_IS_AIMING_AT).is_some_and(|b| b[0] != 0)
        || read::<4>(model + RETICLE_TYPE_HASH_AT).is_some_and(|b| u32::from_le_bytes(b) == SNIPER_RETICLE_HASH)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bad_address_reads_as_nothing_and_a_good_one_as_its_bytes() {
        assert_eq!(read::<4>(8), None);
        let value = 0x1234_5678u32;
        assert_eq!(read::<4>(&value as *const u32 as usize), Some(value.to_le_bytes()));
    }

    #[test]
    fn aiming_follows_the_models_flag_the_scope_and_the_pauses() {
        // A stand-in image: only the slots read, at their offsets from a base
        // that makes them land in our buffers.
        let mut model = [0u8; 0x80];
        let mut image = vec![0u8; MENU_PAUSE + 8];
        let base = image.as_mut_ptr() as usize;
        let slot = (base + RETICLE_DATA_MODEL) as *mut u64;
        let set = |rva: usize, v: u8| unsafe { ((base + rva) as *mut u8).write(v) };
        assert!(!aiming(base), "no model");
        unsafe { slot.write_unaligned(model.as_mut_ptr() as u64) };
        assert!(!aiming(base), "not aiming");
        model[RETICLE_IS_AIMING_AT] = 1;
        assert!(aiming(base));
        set(USER_PAUSE, 1);
        assert!(!aiming(base), "paused");
        set(USER_PAUSE, 0);
        set(UI_FRONTEND_ACTIVE, 1);
        assert!(!aiming(base), "in the frontend");
        set(UI_FRONTEND_ACTIVE, 0);
        model[RETICLE_IS_AIMING_AT] = 0;
        model[RETICLE_TYPE_HASH_AT..RETICLE_TYPE_HASH_AT + 4].copy_from_slice(&SNIPER_RETICLE_HASH.to_le_bytes());
        assert!(aiming(base), "a scope");
        unsafe { slot.write_unaligned(0x10) };
        assert!(!aiming(base), "a pointer that is not one");
    }
}
