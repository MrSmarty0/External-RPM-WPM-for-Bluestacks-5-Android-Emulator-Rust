use std::mem::{size_of, zeroed};
use std::sync::{OnceLock, RwLock};

use super::kernel_structs::utility_bstk;
use super::memory_engine::MemoryEngine;

pub struct BstkMemory {
    memory_engine: MemoryEngine,
    guest_cr3: u64,
}

impl Default for BstkMemory {
    fn default() -> Self {
        Self::new()
    }
}

impl BstkMemory {
    pub fn new() -> Self {
        Self {
            memory_engine: MemoryEngine::new(),
            guest_cr3: 0,
        }
    }

    pub fn setup(&mut self, verbose: bool) -> bool {
        self.memory_engine.initialize(verbose)
    }

    pub fn destroy(&mut self) {
        self.memory_engine.shutdown();
        self.guest_cr3 = 0;
    }

    pub fn set_cr3(&mut self, value: u64) {
        self.guest_cr3 = value;
    }

    pub fn clear_cr3(&mut self) {
        self.guest_cr3 = 0;
    }

    pub fn clear_caches(&self) {
        self.memory_engine.clear_runtime_caches();
    }

    pub fn is_valid(&self) -> bool {
        self.memory_engine.is_initialized()
    }

    pub fn engine(&self) -> &MemoryEngine {
        &self.memory_engine
    }

    pub fn read_bytes(&self, address: u64, buffer: &mut [u8], verbose: bool) -> bool {
        if self.guest_cr3 != 0 && !utility_bstk::is_likely_guest_kernel_pointer(address) {
            return self
                .memory_engine
                .read_guest_user(self.guest_cr3, address, buffer, verbose);
        }
        if utility_bstk::is_likely_guest_kernel_pointer(address) {
            return self.memory_engine.read_guest_kernel(address, buffer, verbose);
        }
        self.memory_engine
            .read_guest_physical(address, buffer, verbose)
    }

    pub fn read<T: Copy>(&self, address: u64, verbose: bool) -> Option<T> {
        let mut val = unsafe { zeroed::<T>() };
        let bytes = unsafe {
            core::slice::from_raw_parts_mut(&mut val as *mut T as *mut u8, size_of::<T>())
        };
        if self.read_bytes(address, bytes, verbose) {
            Some(val)
        } else {
            None
        }
    }

    pub fn read_kernel_bytes(&self, address: u64, buffer: &mut [u8], verbose: bool) -> bool {
        self.memory_engine.read_guest_kernel(address, buffer, verbose)
    }

    pub fn read_kernel<T: Copy>(&self, address: u64, verbose: bool) -> Option<T> {
        self.memory_engine.read_guest_kernel_value::<T>(address, verbose)
    }

    pub fn read_user_bytes(
        &self,
        cr3: u64,
        address: u64,
        buffer: &mut [u8],
        verbose: bool,
    ) -> bool {
        self.memory_engine
            .read_guest_user(cr3, address, buffer, verbose)
    }

    pub fn write_bytes(&self, address: u64, buffer: &[u8], verbose: bool) -> bool {
        if self.guest_cr3 != 0 && !utility_bstk::is_likely_guest_kernel_pointer(address) {
            return self
                .memory_engine
                .write_guest_user(self.guest_cr3, address, buffer, verbose);
        }
        if utility_bstk::is_likely_guest_kernel_pointer(address) {
            return self.memory_engine.write_guest_kernel(address, buffer, verbose);
        }
        self.memory_engine
            .write_guest_physical(address, buffer, verbose)
    }

    pub fn write<T: Copy>(&self, address: u64, value: &T, verbose: bool) -> bool {
        let bytes = unsafe {
            core::slice::from_raw_parts(value as *const T as *const u8, size_of::<T>())
        };
        self.write_bytes(address, bytes, verbose)
    }

    pub fn get_cr3(&self, mm: u64, verbose: bool) -> u64 {
        self.memory_engine.read_mm_cr3(mm, verbose).unwrap_or(0)
    }
}

static GLOBAL_BSTK_MEMORY: OnceLock<RwLock<BstkMemory>> = OnceLock::new();

pub fn global_bstk_memory() -> &'static RwLock<BstkMemory> {
    GLOBAL_BSTK_MEMORY.get_or_init(|| RwLock::new(BstkMemory::new()))
}
