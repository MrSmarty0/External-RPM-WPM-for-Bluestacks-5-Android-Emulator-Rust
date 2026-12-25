use std::mem::{size_of, zeroed};
use std::sync::atomic::{AtomicBool, Ordering};

use super::bluestacks_backend;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EmulatorType {
    BlueStacks,
}

pub static EMULATOR_SELECTED: AtomicBool = AtomicBool::new(false);
pub const MIN_VALID_ADDRESS: u64 = 0x1000;

pub fn setup(_emulator_type: EmulatorType, package_name: Option<&str>) -> bool {
    EMULATOR_SELECTED.store(true, Ordering::Relaxed);
    bluestacks_backend::setup(package_name)
}

pub fn shutdown() {
    bluestacks_backend::shutdown();
}

pub fn is_ready() -> bool {
    bluestacks_backend::is_ready()
}

pub fn clear_caches() {
    bluestacks_backend::clear_caches();
}

pub fn get_module_base(name: &str, idx: usize) -> u64 {
    bluestacks_backend::get_module_base(name, idx)
}

pub fn get_cr3() -> u64 {
    bluestacks_backend::get_cr3()
}

pub fn get_detected_package() -> String {
    bluestacks_backend::get_detected_package()
}

pub fn read_string(addr: u64, max_len: usize, unicode: bool) -> String {
    bluestacks_backend::read_string(addr, max_len, unicode)
}

pub fn raw_read(addr: u64, buf: &mut [u8]) -> bool {
    bluestacks_backend::read(addr, buf)
}

pub fn raw_write(addr: u64, buf: &[u8]) -> bool {
    bluestacks_backend::write(addr, buf)
}

pub fn convert(address: u64) -> Option<u64> {
    if !is_ready() || address <= MIN_VALID_ADDRESS {
        None
    } else {
        Some(address)
    }
}

pub fn read<T: Copy>(addr: u64) -> T {
    let mut val = unsafe { zeroed::<T>() };
    if addr > MIN_VALID_ADDRESS {
        let bytes = unsafe {
            core::slice::from_raw_parts_mut(&mut val as *mut T as *mut u8, size_of::<T>())
        };
        let _ = bluestacks_backend::read(addr, bytes);
    }
    val
}

pub fn read_into<T: Copy>(addr: u64, out: &mut T) -> bool {
    if addr <= MIN_VALID_ADDRESS {
        *out = unsafe { zeroed::<T>() };
        return false;
    }
    let bytes = unsafe {
        core::slice::from_raw_parts_mut(out as *mut T as *mut u8, size_of::<T>())
    };
    bluestacks_backend::read(addr, bytes)
}

pub fn read_fast2<T: Copy>(address: u64) -> Option<T> {
    if address <= MIN_VALID_ADDRESS || !is_ready() {
        return None;
    }
    let mut val = unsafe { zeroed::<T>() };
    let bytes = unsafe {
        core::slice::from_raw_parts_mut(&mut val as *mut T as *mut u8, size_of::<T>())
    };
    if bluestacks_backend::read(address, bytes) {
        Some(val)
    } else {
        None
    }
}

pub fn write<T: Copy>(addr: u64, value: &T) {
    if addr > MIN_VALID_ADDRESS {
        let bytes = unsafe {
            core::slice::from_raw_parts(value as *const T as *const u8, size_of::<T>())
        };
        let _ = bluestacks_backend::write(addr, bytes);
    }
}

pub fn write_fast2<T: Copy>(address: u64, value: &T) -> bool {
    if address <= MIN_VALID_ADDRESS || !is_ready() {
        return false;
    }
    let bytes = unsafe {
        core::slice::from_raw_parts(value as *const T as *const u8, size_of::<T>())
    };
    bluestacks_backend::write(address, bytes)
}
