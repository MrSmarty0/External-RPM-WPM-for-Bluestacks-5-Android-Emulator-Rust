use std::mem::{size_of, zeroed};

use super::kernel_structs::utility_bstk;
use super::memory_engine::MemoryEngine;

pub struct GvaMemoryBridge<'a> {
    memory_engine: Option<&'a MemoryEngine>,
    guest_cr3: u64,
}

impl<'a> Default for GvaMemoryBridge<'a> {
    fn default() -> Self {
        Self::new()
    }
}

impl<'a> GvaMemoryBridge<'a> {
    pub fn new() -> Self {
        Self {
            memory_engine: None,
            guest_cr3: 0,
        }
    }

    pub fn attach(&mut self, memory_engine: &'a MemoryEngine, guest_cr3: u64) {
        self.memory_engine = Some(memory_engine);
        self.guest_cr3 = guest_cr3;
    }

    pub fn is_ready(&self) -> bool {
        self.memory_engine.is_some() && self.guest_cr3 != 0
    }

    pub fn cr3(&self) -> u64 {
        self.guest_cr3
    }

    pub fn read<T: Copy>(&self, guest_va: u64, verbose: bool) -> Option<T> {
        let mut val = unsafe { zeroed::<T>() };
        let bytes = unsafe {
            core::slice::from_raw_parts_mut(&mut val as *mut T as *mut u8, size_of::<T>())
        };
        if self.read_array(guest_va, bytes, verbose) {
            Some(val)
        } else {
            None
        }
    }

    pub fn write<T: Copy>(&self, guest_va: u64, value: &T, verbose: bool) -> bool {
        let bytes = unsafe {
            core::slice::from_raw_parts(value as *const T as *const u8, size_of::<T>())
        };
        self.write_array(guest_va, bytes, verbose)
    }

    pub fn read_array(&self, guest_va: u64, buffer: &mut [u8], verbose: bool) -> bool {
        let Some(engine) = self.memory_engine else {
            return false;
        };
        if self.guest_cr3 == 0 || buffer.is_empty() {
            return false;
        }
        engine.read_gva(self.guest_cr3, guest_va, buffer, verbose)
    }

    pub fn write_array(&self, guest_va: u64, buffer: &[u8], verbose: bool) -> bool {
        let Some(engine) = self.memory_engine else {
            return false;
        };
        if self.guest_cr3 == 0 || buffer.is_empty() {
            return false;
        }
        engine.write_gva(self.guest_cr3, guest_va, buffer, verbose)
    }

    pub fn read_string(
        &self,
        guest_va: u64,
        size: usize,
        unicode: bool,
        verbose: bool,
    ) -> String {
        if !self.is_ready() || guest_va == 0 || size == 0 {
            return String::new();
        }

        let mut string_bytes = vec![0u8; size];
        if !self.read_array(guest_va, &mut string_bytes, verbose) {
            return String::new();
        }

        if !unicode {
            let end = string_bytes
                .iter()
                .position(|&b| b == 0)
                .unwrap_or(string_bytes.len());
            let s = String::from_utf8_lossy(&string_bytes[..end]).into_owned();
            return utility_bstk::sanitize_guest_string(s);
        }

        let wide_len = size / 2;
        if wide_len == 0 {
            return String::new();
        }
        let wide: Vec<u16> = string_bytes[..wide_len * 2]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .take_while(|&w| w != 0)
            .collect();
        let s = String::from_utf16_lossy(&wide);
        utility_bstk::sanitize_guest_string(s)
    }

    pub fn clear_translation_caches(&self) {
        if let Some(engine) = self.memory_engine {
            engine.clear_runtime_caches();
        }
    }
}
