use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::sync::{Mutex, OnceLock, RwLock};

use windows::core::{s, w};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::Diagnostics::Debug::{
    ReadProcessMemory, WriteProcessMemory, IMAGE_NT_HEADERS64, IMAGE_SECTION_HEADER,
};
use windows::Win32::System::Kernel::LIST_ENTRY;
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::Memory::{
    VirtualAllocEx, VirtualFreeEx, VirtualQueryEx, MEMORY_BASIC_INFORMATION, MEM_COMMIT,
    MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READWRITE, PAGE_READWRITE,
};
use windows::Win32::System::SystemInformation::{
    IMAGE_FILE_MACHINE_AMD64,
};
use windows::Win32::System::Threading::{
    CreateRemoteThread, WaitForSingleObject, PROCESS_CREATE_THREAD, PROCESS_QUERY_INFORMATION,
    PROCESS_VM_OPERATION, PROCESS_VM_READ, PROCESS_VM_WRITE,
};

use super::app_config;
use super::kernel_structs::{kernel, utility_bstk};

mod offsets {
    pub const VM_CPU_COUNT: u64 = 0x3C;
    pub const VM_READ_COUNTER: u64 = 0x10AFF0;
    pub const VM_DIRECT_RAM_WINDOW: u64 = 0x104000;
    pub const VM_DIRECT_RAM_TAG: u64 = 0x106000;
    pub const VM_RAM_RANGE_MODE: u64 = 0x106019;
    pub const VM_RANGE_CACHE: u64 = 0x106050;
    pub const VM_RANGE_TREE_ROOT: u64 = 0x106098;
    pub const VM_MMIO2_TABLE: u64 = 0x1060B0;
    pub const VM_CHUNK_CACHE: u64 = 0x106860;
    pub const VM_CHUNK_TREE_ROOT: u64 = 0x106C60;
    pub const VM_PAGE_MAP_CACHE: u64 = 0x106C80;
    pub const VM_CPU_ARRAY: u64 = 0x11FE00;
    pub const BSTK_MAP_CHUNK_RVA: u64 = 0xDA070;
    pub const EXPECTED_PVCPU_DELTA: u64 = 0x120000;
    pub const PEB_LDR: u64 = 0x18;
    pub const RANGE_START: u64 = 0x0;
    pub const RANGE_SIZE: u64 = 0x8;
    pub const RANGE_HOST_BASE: u64 = 0x30;
    pub const RANGE_LEFT: u64 = 0x50;
    pub const RANGE_RIGHT: u64 = 0x58;
    pub const RANGE_PAGE_DESC_TABLE: u64 = 0x70;
    pub const RANGE_PAGE_DESC_STRIDE: u64 = 0x10;
    pub const PAGE_DESC_STATE: u64 = 0x0;
    pub const PAGE_DESC_INFO: u64 = 0x8;
    pub const CHUNK_NODE_LEFT: u64 = 0x0;
    pub const CHUNK_NODE_RIGHT: u64 = 0x8;
    pub const CHUNK_NODE_KEY: u64 = 0x10;
    pub const CHUNK_HOST_BASE: u64 = 0x28;
    pub const MMIO_RANGE_HOST_BASE: u64 = 0x70;
    pub const PAGE_MAP_CACHE_STRIDE: u64 = 0x20;
    pub const PAGE_MAP_CACHED_TAG: u64 = 0x0;
    pub const PAGE_MAP_PAGE_DESC: u64 = 0x8;
    pub const PAGE_MAP_HOST_BASE: u64 = 0x18;
    pub const REMOTE_STUB_PVM: usize = 6;
    pub const REMOTE_STUB_CHUNK_ID: usize = 15;
    pub const REMOTE_STUB_RESULT_PTR_0: usize = 21;
    pub const REMOTE_STUB_TARGET_FN: usize = 31;
    pub const REMOTE_STUB_RESULT_PTR_1: usize = 43;
}

mod consts {
    pub const LONG_MODE_PAGE_FRAME_MASK: u64 = 0x000F_FFFF_FFFF_F000;
    pub const PAGE_SIZE: u64 = 0x1000;
    pub const LARGE_PAGE_1GB_MASK: u64 = 0x000F_FFFF_FFE0_0000;
    pub const LARGE_PAGE_2MB_MASK: u64 = 0x000F_FFFF_FFE0_0000;
    pub const USER_POINTER_MIN: u64 = 0x10000;
    pub const USER_POINTER_MAX: u64 = 0x0000_7FFF_FFFF_FFFF;
    pub const READ_COUNTER_LIMIT: u64 = 1_000_000_000_000;
    pub const DIRECT_STATE_MASK_HIGH: u64 = 0x7_0000_0000_0000;
    pub const DIRECT_STATE_MASK_LOW: u64 = 0x0FFF_FFFF_FFF0_00;
    pub const PRESENT_BIT: u64 = 1 << 0;
    pub const PAGE_SIZE_BIT: u64 = 1 << 7;
    pub const PAGE_MASK: u64 = !0xFFF;
    pub const PAGE_OFFSET_MASK: u64 = 0xFFF;
    pub const CHUNK_CACHE_MASK: u32 = 0x3F;
    pub const RANGE_CACHE_MASK: u64 = 0x7;
    pub const PAGE_MAP_CACHE_MASK: u64 = 0xFF;
    pub const REMOTE_STUB_SIZE: usize = 64;

    pub const IMAGE_DOS_SIGNATURE: u16 = 0x5A4D;
    pub const IMAGE_NT_SIGNATURE: u32 = 0x0000_4550;
    pub const IMAGE_SCN_MEM_EXECUTE: u32 = 0x2000_0000;
    pub const IMAGE_SCN_MEM_READ: u32 = 0x4000_0000;

    pub const MAX_GVA_CACHE_ENTRIES: usize = 262_144;
    pub const MAX_GVA_HOST_CACHE_ENTRIES: usize = 262_144;
    pub const MAX_PHYS_CACHE_ENTRIES: usize = 262_144;
}

#[inline]
fn is_likely_user_pointer(value: u64) -> bool {
    value >= consts::USER_POINTER_MIN && value < consts::USER_POINTER_MAX
}

#[inline]
fn verbose_log(verbose: bool, message: &str) {
    if verbose {
        println!("{message}");
    }
}

#[inline]
fn nt_success(status: i32) -> bool {
    status >= 0
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ImageDosHeader {
    e_magic: u16,
    _pad: [u16; 29],
    e_lfanew: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct UnicodeString {
    length: u16,
    maximum_length: u16,
    buffer: *mut u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ObjectAttributes {
    length: u32,
    root_directory: HANDLE,
    object_name: *mut UnicodeString,
    attributes: u32,
    security_descriptor: *mut c_void,
    security_quality_of_service: *mut c_void,
}

impl Default for ObjectAttributes {
    fn default() -> Self {
        unsafe { zeroed() }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ClientId {
    unique_process: HANDLE,
    unique_thread: HANDLE,
}

impl Default for ClientId {
    fn default() -> Self {
        unsafe { zeroed() }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SystemProcessInformation {
    next_entry_offset: u32,
    number_of_threads: u32,
    reserved_0: [u8; 48],
    image_name: UnicodeString,
    base_priority: i32,
    unique_process_id: HANDLE,
    reserved_1: *mut c_void,
    handle_count: u32,
    session_id: u32,
    reserved_2: *mut c_void,
    peak_virtual_size: usize,
    virtual_size: usize,
    reserved_3: u32,
    peak_working_set_size: usize,
    working_set_size: usize,
    reserved_4: *mut c_void,
    quota_paged_pool_usage: usize,
    reserved_5: *mut c_void,
    quota_non_paged_pool_usage: usize,
    pagefile_usage: usize,
    peak_pagefile_usage: usize,
    private_page_count: usize,
    read_operation_count: i64,
    write_operation_count: i64,
    other_operation_count: i64,
    read_transfer_count: i64,
    write_transfer_count: i64,
    other_transfer_count: i64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ProcessBasicInformation {
    exit_status: i32,
    peb_base_address: *mut c_void,
    affinity_mask: usize,
    base_priority: i32,
    unique_process_id: usize,
    inherited_process_id: usize,
}

impl Default for ProcessBasicInformation {
    fn default() -> Self {
        unsafe { zeroed() }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct PebLdrData {
    length: u32,
    initialized: u8,
    ss_handle: HANDLE,
    in_load_order_module_list: LIST_ENTRY,
    in_memory_order_module_list: LIST_ENTRY,
    in_initialization_module_list: LIST_ENTRY,
}

impl Default for PebLdrData {
    fn default() -> Self {
        unsafe { zeroed() }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct LdrDataTableEntry {
    in_load_order_links: LIST_ENTRY,
    in_memory_order_links: LIST_ENTRY,
    in_initialization_order_links: LIST_ENTRY,
    dll_base: *mut c_void,
    entry_point: *mut c_void,
    size_of_image: u32,
    full_dll_name: UnicodeString,
    base_dll_name: UnicodeString,
}

impl Default for LdrDataTableEntry {
    fn default() -> Self {
        unsafe { zeroed() }
    }
}

type FnNtQuerySystemInformation =
    unsafe extern "system" fn(u32, *mut c_void, u32, *mut u32) -> i32;
type FnNtOpenProcess =
    unsafe extern "system" fn(*mut HANDLE, u32, *mut ObjectAttributes, *mut ClientId) -> i32;
type FnNtQueryInformationProcess =
    unsafe extern "system" fn(HANDLE, u32, *mut c_void, u32, *mut u32) -> i32;

fn get_nt_proc(name: &windows::core::PCSTR) -> Option<*const c_void> {
    unsafe {
        let ntdll = GetModuleHandleW(w!("ntdll.dll")).ok()?;
        let proc = GetProcAddress(ntdll, *name)?;
        Some(proc as *const c_void)
    }
}

fn nt_open_process_fn() -> Option<FnNtOpenProcess> {
    static FN: OnceLock<Option<usize>> = OnceLock::new();
    let ptr = *FN.get_or_init(|| get_nt_proc(&s!("NtOpenProcess")).map(|p| p as usize));
    ptr.map(|addr| unsafe { core::mem::transmute::<usize, FnNtOpenProcess>(addr) })
}

fn nt_query_system_information_fn() -> Option<FnNtQuerySystemInformation> {
    static FN: OnceLock<Option<usize>> = OnceLock::new();
    let ptr = *FN
        .get_or_init(|| get_nt_proc(&s!("NtQuerySystemInformation")).map(|p| p as usize));
    ptr.map(|addr| unsafe { core::mem::transmute::<usize, FnNtQuerySystemInformation>(addr) })
}

fn nt_query_information_process_fn() -> Option<FnNtQueryInformationProcess> {
    static FN: OnceLock<Option<usize>> = OnceLock::new();
    let ptr = *FN
        .get_or_init(|| get_nt_proc(&s!("NtQueryInformationProcess")).map(|p| p as usize));
    ptr.map(|addr| unsafe { core::mem::transmute::<usize, FnNtQueryInformationProcess>(addr) })
}

fn open_process_nt(process_id: u32, access_mask: u32) -> Option<HANDLE> {
    let nt_open_process = nt_open_process_fn()?;
    let mut process_handle = HANDLE::default();
    let mut object_attributes = ObjectAttributes {
        length: size_of::<ObjectAttributes>() as u32,
        ..Default::default()
    };
    let mut client_id = ClientId {
        unique_process: HANDLE(process_id as usize as *mut c_void),
        unique_thread: HANDLE::default(),
    };

    let status = unsafe {
        nt_open_process(
            &mut process_handle,
            access_mask,
            &mut object_attributes,
            &mut client_id,
        )
    };
    if !nt_success(status) || process_handle.is_invalid() || process_handle.0.is_null() {
        return None;
    }
    Some(process_handle)
}

#[derive(Clone, Debug, Default)]
pub struct ModuleInfo {
    pub name: String,
    pub path: String,
    pub base: u64,
    pub size: u32,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct VmInfo {
    pub pvm: u64,
    pub pvcpu_0: u64,
    pub cpu_count: u32,
    pub read_counter: u64,
    pub region_size: u64,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct TranslationResult {
    pub guest_physical: u64,
    pub host_pointer: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct GvaPageKey {
    cr3_page: u64,
    va_page: u64,
}

#[derive(Default)]
struct TranslationCaches {
    gva_to_physical_page: HashMap<GvaPageKey, u64>,
    gva_to_host_page: HashMap<GvaPageKey, u64>,
    phys_to_host_page: HashMap<u64, u64>,
}

pub struct MemoryEngine {
    process_handle: Option<HANDLE>,
    process_id_value: u32,
    module_info_value: ModuleInfo,
    vm_info_value: VmInfo,
    bstk_module_base: u64,
    resolved_map_chunk_rva: u64,
    caches: RwLock<TranslationCaches>,
    chunk_map_mutex: Mutex<()>,
}

// HANDLE is an opaque OS handle; MemoryEngine serializes/protects shared state via RwLock/Mutex.
unsafe impl Send for MemoryEngine {}
unsafe impl Sync for MemoryEngine {}

impl Default for MemoryEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for MemoryEngine {
    fn drop(&mut self) {
        self.shutdown();
    }
}

impl MemoryEngine {
    pub fn new() -> Self {
        Self {
            process_handle: None,
            process_id_value: 0,
            module_info_value: ModuleInfo::default(),
            vm_info_value: VmInfo::default(),
            bstk_module_base: 0,
            resolved_map_chunk_rva: 0,
            caches: RwLock::new(TranslationCaches::default()),
            chunk_map_mutex: Mutex::new(()),
        }
    }

    pub fn initialize(&mut self, verbose: bool) -> bool {
        self.reset();

        let Some(process_id) = Self::find_process_id_by_name(app_config::DEFAULT_PROCESS_NAME)
        else {
            verbose_log(verbose, "[mem] process not found");
            return false;
        };

        verbose_log(verbose, &format!("[mem] process id={process_id}"));

        let access = PROCESS_QUERY_INFORMATION.0
            | PROCESS_VM_READ.0
            | PROCESS_VM_WRITE.0
            | PROCESS_VM_OPERATION.0;
        let Some(handle) = open_process_nt(process_id, access) else {
            verbose_log(verbose, "[mem] open process failed");
            self.reset();
            return false;
        };

        self.process_handle = Some(handle);
        self.process_id_value = process_id;

        let Some(module_info) =
            Self::find_module_in_process(process_id, app_config::DEFAULT_MODULE_NAME)
        else {
            verbose_log(verbose, "[mem] module not found");
            self.reset();
            return false;
        };

        self.module_info_value = module_info;
        self.bstk_module_base = self.module_info_value.base;
        verbose_log(
            verbose,
            &format!(
                "[mem] module base={}",
                utility_bstk::hex(self.module_info_value.base)
            ),
        );

        self.resolved_map_chunk_rva = self.resolve_map_chunk_rva();

        let Some(vm_info) = self.locate_vm_info(verbose) else {
            verbose_log(verbose, "[mem] vm info not found");
            self.reset();
            return false;
        };

        self.vm_info_value = vm_info;

        if let Ok(mut caches) = self.caches.write() {
            caches.gva_to_physical_page.reserve(65536);
            caches.gva_to_host_page.reserve(65536);
            caches.phys_to_host_page.reserve(65536);
        }

        verbose_log(verbose, "memory engine initialized");
        true
    }

    pub fn shutdown(&mut self) {
        self.reset();
    }

    pub fn is_initialized(&self) -> bool {
        self.process_handle.is_some()
            && self.process_id_value != 0
            && self.vm_info_value.pvm != 0
            && self.vm_info_value.pvcpu_0 != 0
    }

    pub fn process_id(&self) -> u32 {
        self.process_id_value
    }

    pub fn module(&self) -> &ModuleInfo {
        &self.module_info_value
    }

    pub fn vm_info(&self) -> &VmInfo {
        &self.vm_info_value
    }

    pub fn pvm(&self) -> u64 {
        self.vm_info_value.pvm
    }

    pub fn pvcpu(&self) -> u64 {
        self.vm_info_value.pvcpu_0
    }

    pub fn clear_runtime_caches(&self) {
        self.clear_translation_caches();
    }

    fn resolve_map_chunk_rva(&self) -> u64 {
        let mut rva = offsets::BSTK_MAP_CHUNK_RVA;
        if self.bstk_module_base == 0 || self.module_info_value.size <= 0x1000 {
            return rva;
        }

        let Some(dos) = self.read_host_value::<ImageDosHeader>(self.bstk_module_base) else {
            return rva;
        };
        if dos.e_magic != consts::IMAGE_DOS_SIGNATURE {
            return rva;
        }

        let nt_addr = self.bstk_module_base.wrapping_add(dos.e_lfanew as u64);
        let Some(nt) = self.read_host_value::<IMAGE_NT_HEADERS64>(nt_addr) else {
            return rva;
        };
        if nt.Signature != consts::IMAGE_NT_SIGNATURE
            || nt.FileHeader.Machine != IMAGE_FILE_MACHINE_AMD64
            || nt.FileHeader.NumberOfSections == 0
            || nt.FileHeader.NumberOfSections > 64
        {
            return rva;
        }

        let num_secs = nt.FileHeader.NumberOfSections as usize;
        let mut secs = vec![unsafe { zeroed::<IMAGE_SECTION_HEADER>() }; num_secs];
        let sec_table = nt_addr
            + size_of::<u32>() as u64
            + size_of::<windows::Win32::System::Diagnostics::Debug::IMAGE_FILE_HEADER>() as u64
            + nt.FileHeader.SizeOfOptionalHeader as u64;

        let sec_bytes = unsafe {
            core::slice::from_raw_parts_mut(
                secs.as_mut_ptr() as *mut u8,
                num_secs * size_of::<IMAGE_SECTION_HEADER>(),
            )
        };
        if !self.read_host_bytes(sec_table, sec_bytes) {
            return rva;
        }

        let needle = b"int __cdecl pgmR3PhysChunkMap(struct VM *,unsigned int,struct PGMCHUNKR3MAP **)";
        let mut str_rva = 0u64;

        for s in &secs {
            let vsize = unsafe { s.Misc.VirtualSize };
            if (s.Characteristics.0 & consts::IMAGE_SCN_MEM_READ) != 0
                && (s.Characteristics.0 & consts::IMAGE_SCN_MEM_EXECUTE) == 0
                && (vsize as usize) >= needle.len()
            {
                let sz = (vsize as usize).min(8 * 1024 * 1024);
                let mut buf = vec![0u8; sz];
                if self.read_host_bytes(self.bstk_module_base + s.VirtualAddress as u64, &mut buf) {
                    if let Some(pos) = buf.windows(needle.len()).position(|w| w == needle) {
                        str_rva = s.VirtualAddress as u64 + pos as u64;
                        break;
                    }
                }
            }
        }

        if str_rva != 0 {
            for s in &secs {
                let vsize = unsafe { s.Misc.VirtualSize };
                if (s.Characteristics.0 & consts::IMAGE_SCN_MEM_EXECUTE) != 0 && vsize > 32 {
                    let sz = (vsize as usize).min(16 * 1024 * 1024);
                    let mut tb = vec![0u8; sz];
                    if self.read_host_bytes(self.bstk_module_base + s.VirtualAddress as u64, &mut tb)
                    {
                        for i in 0..sz.saturating_sub(7) {
                            if (tb[i] == 0x48 || tb[i] == 0x4C)
                                && tb[i + 1] == 0x8D
                                && (tb[i + 2] & 0xC7) == 0x05
                            {
                                let disp = i32::from_le_bytes([
                                    tb[i + 3],
                                    tb[i + 4],
                                    tb[i + 5],
                                    tb[i + 6],
                                ]);
                                let target_rva = (s.VirtualAddress as i64
                                    + i as i64
                                    + 7
                                    + disp as i64) as u64;
                                if target_rva == str_rva {
                                    let mut j = i;
                                    while j > 0 && j + 0x400 > i {
                                        if tb[j - 1] == 0xCC
                                            && ((j >= 2 && tb[j - 2] == 0xCC)
                                                || ((s.VirtualAddress as usize + j) & 0xF) == 0)
                                        {
                                            if matches!(
                                                tb[j],
                                                0x48 | 0x40 | 0x4C | 0x55 | 0x53 | 0x57
                                            ) {
                                                rva = s.VirtualAddress as u64 + j as u64;
                                                break;
                                            }
                                        }
                                        j -= 1;
                                    }
                                    break;
                                }
                            }
                        }
                    }
                    break;
                }
            }
        }

        rva
    }

    fn reset(&mut self) {
        self.clear_translation_caches();

        if let Some(handle) = self.process_handle.take() {
            unsafe {
                let _ = CloseHandle(handle);
            }
        }

        self.process_id_value = 0;
        self.module_info_value = ModuleInfo::default();
        self.vm_info_value = VmInfo::default();
        self.bstk_module_base = 0;
        self.resolved_map_chunk_rva = 0;
    }

    fn read_host_bytes(&self, address: u64, buffer: &mut [u8]) -> bool {
        let Some(handle) = self.process_handle else {
            return false;
        };
        if buffer.is_empty() {
            return false;
        }

        let mut bytes_read = 0usize;
        let ok = unsafe {
            ReadProcessMemory(
                handle,
                address as *const c_void,
                buffer.as_mut_ptr() as *mut c_void,
                buffer.len(),
                Some(&mut bytes_read),
            )
            .is_ok()
        };
        ok && bytes_read == buffer.len()
    }

    fn write_host_bytes(&self, address: u64, buffer: &[u8]) -> bool {
        let Some(handle) = self.process_handle else {
            return false;
        };
        if buffer.is_empty() {
            return false;
        }

        let mut bytes_written = 0usize;
        let ok = unsafe {
            WriteProcessMemory(
                handle,
                address as *const c_void,
                buffer.as_ptr() as *const c_void,
                buffer.len(),
                Some(&mut bytes_written),
            )
            .is_ok()
        };
        ok && bytes_written == buffer.len()
    }

    fn read_host_value<T: Copy>(&self, address: u64) -> Option<T> {
        let mut val = unsafe { zeroed::<T>() };
        let bytes = unsafe {
            core::slice::from_raw_parts_mut(&mut val as *mut T as *mut u8, size_of::<T>())
        };
        if self.read_host_bytes(address, bytes) {
            Some(val)
        } else {
            None
        }
    }

    fn clear_translation_caches(&self) {
        if let Ok(mut caches) = self.caches.write() {
            caches.gva_to_physical_page.clear();
            caches.gva_to_host_page.clear();
            caches.phys_to_host_page.clear();
        }
    }

    fn lookup_cached_physical_page(&self, guest_cr3: u64, guest_va: u64) -> Option<u64> {
        let key = GvaPageKey {
            cr3_page: guest_cr3 & consts::LONG_MODE_PAGE_FRAME_MASK,
            va_page: guest_va & consts::PAGE_MASK,
        };
        self.caches
            .read()
            .ok()?
            .gva_to_physical_page
            .get(&key)
            .copied()
    }

    fn store_cached_physical_page(&self, guest_cr3: u64, guest_va: u64, guest_phys_page: u64) {
        let key = GvaPageKey {
            cr3_page: guest_cr3 & consts::LONG_MODE_PAGE_FRAME_MASK,
            va_page: guest_va & consts::PAGE_MASK,
        };
        if let Ok(mut caches) = self.caches.write() {
            if caches.gva_to_physical_page.len() >= consts::MAX_GVA_CACHE_ENTRIES {
                caches.gva_to_physical_page.clear();
            }
            caches
                .gva_to_physical_page
                .insert(key, guest_phys_page & consts::PAGE_MASK);
        }
    }

    fn invalidate_cached_physical_page(&self, guest_cr3: u64, guest_va: u64) {
        let key = GvaPageKey {
            cr3_page: guest_cr3 & consts::LONG_MODE_PAGE_FRAME_MASK,
            va_page: guest_va & consts::PAGE_MASK,
        };
        if let Ok(mut caches) = self.caches.write() {
            caches.gva_to_physical_page.remove(&key);
            caches.gva_to_host_page.remove(&key);
        }
    }

    fn lookup_cached_host_page_by_gva(&self, guest_cr3: u64, guest_va: u64) -> Option<u64> {
        let key = GvaPageKey {
            cr3_page: guest_cr3 & consts::LONG_MODE_PAGE_FRAME_MASK,
            va_page: guest_va & consts::PAGE_MASK,
        };
        self.caches.read().ok()?.gva_to_host_page.get(&key).copied()
    }

    fn store_cached_host_page_by_gva(&self, guest_cr3: u64, guest_va: u64, host_page_base: u64) {
        let key = GvaPageKey {
            cr3_page: guest_cr3 & consts::LONG_MODE_PAGE_FRAME_MASK,
            va_page: guest_va & consts::PAGE_MASK,
        };
        if let Ok(mut caches) = self.caches.write() {
            if caches.gva_to_host_page.len() >= consts::MAX_GVA_HOST_CACHE_ENTRIES {
                caches.gva_to_host_page.clear();
            }
            caches
                .gva_to_host_page
                .insert(key, host_page_base & consts::PAGE_MASK);
        }
    }

    fn invalidate_cached_host_page_by_gva(&self, guest_cr3: u64, guest_va: u64) {
        let key = GvaPageKey {
            cr3_page: guest_cr3 & consts::LONG_MODE_PAGE_FRAME_MASK,
            va_page: guest_va & consts::PAGE_MASK,
        };
        if let Ok(mut caches) = self.caches.write() {
            caches.gva_to_host_page.remove(&key);
        }
    }

    fn lookup_cached_host_page(&self, guest_phys: u64) -> Option<u64> {
        let guest_phys_page = guest_phys & consts::PAGE_MASK;
        self.caches
            .read()
            .ok()?
            .phys_to_host_page
            .get(&guest_phys_page)
            .copied()
    }

    fn store_cached_host_page(&self, guest_phys: u64, host_page_base: u64) {
        let guest_phys_page = guest_phys & consts::PAGE_MASK;
        if let Ok(mut caches) = self.caches.write() {
            if caches.phys_to_host_page.len() >= consts::MAX_PHYS_CACHE_ENTRIES {
                caches.phys_to_host_page.clear();
            }
            caches
                .phys_to_host_page
                .insert(guest_phys_page, host_page_base & consts::PAGE_MASK);
        }
    }

    fn invalidate_cached_host_page(&self, guest_phys: u64) {
        let guest_phys_page = guest_phys & consts::PAGE_MASK;
        if let Ok(mut caches) = self.caches.write() {
            caches.phys_to_host_page.remove(&guest_phys_page);
        }
    }

    fn locate_vm_info(&self, verbose: bool) -> Option<VmInfo> {
        let handle = self.process_handle?;
        let mut memory_info = unsafe { zeroed::<MEMORY_BASIC_INFORMATION>() };
        let mut current_address: usize = 0;
        let mut fallback_result: Option<VmInfo> = None;

        unsafe {
            while VirtualQueryEx(
                handle,
                Some(current_address as *const c_void),
                &mut memory_info,
                size_of::<MEMORY_BASIC_INFORMATION>(),
            ) == size_of::<MEMORY_BASIC_INFORMATION>()
            {
                let protection = memory_info.Protect.0 & 0xFF;
                let readable_writable =
                    protection == PAGE_READWRITE.0 || protection == PAGE_EXECUTE_READWRITE.0;

                if memory_info.State == MEM_COMMIT
                    && readable_writable
                    && memory_info.RegionSize >= 128 * 1024
                {
                    let candidate = memory_info.BaseAddress as u64;

                    let cpu_count_opt = self.read_host_value::<u32>(candidate + offsets::VM_CPU_COUNT);
                    let cpu_count_ok = matches!(cpu_count_opt, Some(c) if (1..=8).contains(&c));
                    let cpu_window_ok =
                        offsets::VM_CPU_ARRAY + size_of::<u64>() as u64 <= memory_info.RegionSize as u64;
                    let cpu_0_opt = self.read_host_value::<u64>(candidate + offsets::VM_CPU_ARRAY);
                    let cpu_0_read_ok =
                        matches!(cpu_0_opt, Some(c) if is_likely_user_pointer(c));
                    let cpu_0_ok = cpu_0_read_ok
                        && cpu_0_opt == Some(candidate + offsets::EXPECTED_PVCPU_DELTA);

                    let read_counter_opt = [offsets::VM_READ_COUNTER, 0x10AF60, 0x10AF40]
                        .into_iter()
                        .find_map(|off| {
                            let rc = self.read_host_value::<u64>(candidate + off)?;
                            if rc != 0 && rc <= consts::READ_COUNTER_LIMIT {
                                Some(rc)
                            } else {
                                None
                            }
                        });

                    if cpu_count_ok && cpu_window_ok && cpu_0_ok {
                        if let Some(read_counter) = read_counter_opt {
                            return Some(VmInfo {
                                pvm: candidate,
                                pvcpu_0: cpu_0_opt.unwrap_or(0),
                                cpu_count: cpu_count_opt.unwrap_or(0),
                                read_counter,
                                region_size: memory_info.RegionSize as u64,
                            });
                        }
                    }

                    if fallback_result.is_none()
                        && cpu_count_ok
                        && cpu_window_ok
                        && cpu_0_read_ok
                        && memory_info.RegionSize as u64 == offsets::EXPECTED_PVCPU_DELTA
                    {
                        if let Some(read_counter) = read_counter_opt {
                            fallback_result = Some(VmInfo {
                                pvm: candidate,
                                pvcpu_0: cpu_0_opt.unwrap_or(0),
                                cpu_count: cpu_count_opt.unwrap_or(0),
                                read_counter,
                                region_size: memory_info.RegionSize as u64,
                            });
                        }
                    }
                }

                let next_addr = current_address.saturating_add(memory_info.RegionSize);
                if next_addr <= current_address {
                    break;
                }
                current_address = next_addr;
            }
        }

        if let Some(fb) = fallback_result {
            verbose_log(
                verbose,
                &format!(
                    "[mem] using fallback vm candidate base={}",
                    utility_bstk::hex(fb.pvm)
                ),
            );
            return Some(fb);
        }

        None
    }

    fn find_process_id_by_name(process_name: &str) -> Option<u32> {
        let nt_query = nt_query_system_information_fn()?;
        let mut buffer_size = 0u32;
        unsafe {
            let _ = nt_query(5, core::ptr::null_mut(), 0, &mut buffer_size);
        }
        if buffer_size == 0 {
            return None;
        }

        let mut buffer = vec![0u8; buffer_size as usize + 0x1000];
        let status = unsafe {
            nt_query(
                5,
                buffer.as_mut_ptr() as *mut c_void,
                buffer.len() as u32,
                &mut buffer_size,
            )
        };
        if !nt_success(status) {
            return None;
        }

        let wanted_lower = process_name.to_ascii_lowercase();
        let mut offset = 0usize;

        while offset + size_of::<SystemProcessInformation>() <= buffer.len() {
            let current = unsafe {
                &*(buffer.as_ptr().add(offset) as *const SystemProcessInformation)
            };

            if !current.image_name.buffer.is_null() && current.image_name.length > 0 {
                let char_len = (current.image_name.length as usize) / size_of::<u16>();
                let slice =
                    unsafe { core::slice::from_raw_parts(current.image_name.buffer, char_len) };
                let name = String::from_utf16_lossy(slice);
                if name.to_ascii_lowercase() == wanted_lower {
                    return Some(current.unique_process_id.0 as usize as u32);
                }
            }

            if current.next_entry_offset == 0 {
                break;
            }
            offset += current.next_entry_offset as usize;
        }

        None
    }

    fn find_module_in_process(process_id: u32, module_name: &str) -> Option<ModuleInfo> {
        let nt_query_proc = nt_query_information_process_fn()?;
        let handle = open_process_nt(
            process_id,
            PROCESS_QUERY_INFORMATION.0 | PROCESS_VM_READ.0,
        )?;

        let mut pbi = ProcessBasicInformation::default();
        let status = unsafe {
            nt_query_proc(
                handle,
                0,
                &mut pbi as *mut _ as *mut c_void,
                size_of::<ProcessBasicInformation>() as u32,
                core::ptr::null_mut(),
            )
        };
        if !nt_success(status) || pbi.peb_base_address.is_null() {
            unsafe {
                let _ = CloseHandle(handle);
            }
            return None;
        }

        let mut loader_ptr: usize = 0;
        let mut bytes_read = 0usize;
        let ldr_ptr_ok = unsafe {
            ReadProcessMemory(
                handle,
                (pbi.peb_base_address as usize + offsets::PEB_LDR as usize) as *const c_void,
                &mut loader_ptr as *mut _ as *mut c_void,
                size_of::<usize>(),
                Some(&mut bytes_read),
            )
            .is_ok()
        };
        if !ldr_ptr_ok || loader_ptr == 0 {
            unsafe {
                let _ = CloseHandle(handle);
            }
            return None;
        }

        let mut loader_data = PebLdrData::default();
        let ldr_ok = unsafe {
            ReadProcessMemory(
                handle,
                loader_ptr as *const c_void,
                &mut loader_data as *mut _ as *mut c_void,
                size_of::<PebLdrData>(),
                Some(&mut bytes_read),
            )
            .is_ok()
        };
        if !ldr_ok {
            unsafe {
                let _ = CloseHandle(handle);
            }
            return None;
        }

        let wanted_lower = module_name.to_ascii_lowercase();
        let start_node =
            loader_ptr + core::mem::offset_of!(PebLdrData, in_load_order_module_list);
        let mut current_node = loader_data.in_load_order_module_list.Flink as usize;

        for _ in 0..512 {
            if current_node == 0 || current_node == start_node {
                break;
            }

            let mut entry = LdrDataTableEntry::default();
            let entry_ok = unsafe {
                ReadProcessMemory(
                    handle,
                    current_node as *const c_void,
                    &mut entry as *mut _ as *mut c_void,
                    size_of::<LdrDataTableEntry>(),
                    Some(&mut bytes_read),
                )
                .is_ok()
            };
            if !entry_ok {
                break;
            }

            if !entry.base_dll_name.buffer.is_null()
                && entry.base_dll_name.length > 0
                && entry.base_dll_name.length <= 512
            {
                let wchar_count = (entry.base_dll_name.length as usize) / size_of::<u16>();
                let mut name_buf = vec![0u16; wchar_count];
                let name_ok = unsafe {
                    ReadProcessMemory(
                        handle,
                        entry.base_dll_name.buffer as *const c_void,
                        name_buf.as_mut_ptr() as *mut c_void,
                        entry.base_dll_name.length as usize,
                        Some(&mut bytes_read),
                    )
                    .is_ok()
                };
                if name_ok {
                    let base_name = String::from_utf16_lossy(&name_buf);
                    if base_name.to_ascii_lowercase() == wanted_lower {
                        let mut full_path = String::new();
                        if !entry.full_dll_name.buffer.is_null() && entry.full_dll_name.length != 0
                        {
                            let path_wchars =
                                (entry.full_dll_name.length as usize) / size_of::<u16>();
                            let mut path_buf = vec![0u16; path_wchars];
                            let path_ok = unsafe {
                                ReadProcessMemory(
                                    handle,
                                    entry.full_dll_name.buffer as *const c_void,
                                    path_buf.as_mut_ptr() as *mut c_void,
                                    entry.full_dll_name.length as usize,
                                    Some(&mut bytes_read),
                                )
                                .is_ok()
                            };
                            if path_ok {
                                full_path = String::from_utf16_lossy(&path_buf);
                            }
                        }

                        unsafe {
                            let _ = CloseHandle(handle);
                        }
                        return Some(ModuleInfo {
                            name: base_name,
                            path: full_path,
                            base: entry.dll_base as u64,
                            size: entry.size_of_image,
                        });
                    }
                }
            }

            current_node = entry.in_load_order_links.Flink as usize;
        }

        unsafe {
            let _ = CloseHandle(handle);
        }
        None
    }

    fn map_chunk_via_bstk_vmm(&self, chunk_id: u32, verbose: bool) -> Option<u64> {
        if self.bstk_module_base == 0 || self.process_id_value == 0 {
            return None;
        }

        // Serialize remote pgmR3PhysChunkMap calls: RTAvlU32Insert panics (__debugbreak) on duplicate chunk_id.
        let _chunk_lock = self.chunk_map_mutex.lock().ok()?;
        if let Some(existing) = self.find_chunk_from_cache(chunk_id) {
            return Some(existing);
        }
        if let Some(existing) = self.find_chunk_from_tree(chunk_id, verbose) {
            return Some(existing);
        }

        let access = PROCESS_CREATE_THREAD.0
            | PROCESS_QUERY_INFORMATION.0
            | PROCESS_VM_OPERATION.0
            | PROCESS_VM_READ.0
            | PROCESS_VM_WRITE.0;
        let remote_process = open_process_nt(self.process_id_value, access)?;

        #[repr(C)]
        #[derive(Clone, Copy, Default)]
        struct RemoteChunkMapResult {
            chunk_pointer: u64,
            status: i64,
        }

        let total_size = size_of::<RemoteChunkMapResult>() + consts::REMOTE_STUB_SIZE;
        let remote_memory = unsafe {
            VirtualAllocEx(
                remote_process,
                None,
                total_size,
                MEM_COMMIT | MEM_RESERVE,
                PAGE_EXECUTE_READWRITE,
            )
        };
        if remote_memory.is_null() {
            unsafe {
                let _ = CloseHandle(remote_process);
            }
            return None;
        }

        let remote_result = remote_memory as u64;
        let remote_code = remote_result + size_of::<RemoteChunkMapResult>() as u64;
        let rva = if self.resolved_map_chunk_rva != 0 {
            self.resolved_map_chunk_rva
        } else {
            offsets::BSTK_MAP_CHUNK_RVA
        };
        let remote_fn = self.bstk_module_base + rva;

        let mut fn_probe = [0u8; 4];
        if !self.read_host_bytes(remote_fn, &mut fn_probe)
            || (fn_probe[0] == 0xCC && fn_probe[1] == 0xCC)
            || fn_probe == [0, 0, 0, 0]
        {
            unsafe {
                let _ = VirtualFreeEx(remote_process, remote_memory, 0, MEM_RELEASE);
                let _ = CloseHandle(remote_process);
            }
            return None;
        }

        let mut stub: [u8; consts::REMOTE_STUB_SIZE] = [
            0x48, 0x83, 0xEC, 0x28, 0x48, 0xB9, 0, 0, 0, 0, 0, 0, 0, 0, 0xBA, 0, 0, 0, 0, 0x49,
            0xB8, 0, 0, 0, 0, 0, 0, 0, 0, 0x48, 0xB8, 0, 0, 0, 0, 0, 0, 0, 0, 0xFF, 0xD0, 0x48,
            0xB9, 0, 0, 0, 0, 0, 0, 0, 0, 0x48, 0x63, 0xC0, 0x48, 0x89, 0x41, 0x08, 0x48, 0x83,
            0xC4, 0x28, 0xC3, 0x00,
        ];

        stub[offsets::REMOTE_STUB_PVM..offsets::REMOTE_STUB_PVM + 8]
            .copy_from_slice(&self.vm_info_value.pvm.to_le_bytes());
        stub[offsets::REMOTE_STUB_CHUNK_ID..offsets::REMOTE_STUB_CHUNK_ID + 4]
            .copy_from_slice(&chunk_id.to_le_bytes());
        stub[offsets::REMOTE_STUB_RESULT_PTR_0..offsets::REMOTE_STUB_RESULT_PTR_0 + 8]
            .copy_from_slice(&remote_result.to_le_bytes());
        stub[offsets::REMOTE_STUB_TARGET_FN..offsets::REMOTE_STUB_TARGET_FN + 8]
            .copy_from_slice(&remote_fn.to_le_bytes());
        stub[offsets::REMOTE_STUB_RESULT_PTR_1..offsets::REMOTE_STUB_RESULT_PTR_1 + 8]
            .copy_from_slice(&remote_result.to_le_bytes());

        let initial_result = RemoteChunkMapResult::default();
        let mut bytes_written = 0usize;
        let write_ok = unsafe {
            WriteProcessMemory(
                remote_process,
                remote_memory,
                &initial_result as *const _ as *const c_void,
                size_of::<RemoteChunkMapResult>(),
                Some(&mut bytes_written),
            )
            .is_ok()
                && bytes_written == size_of::<RemoteChunkMapResult>()
                && WriteProcessMemory(
                    remote_process,
                    remote_code as *const c_void,
                    stub.as_ptr() as *const c_void,
                    stub.len(),
                    Some(&mut bytes_written),
                )
                .is_ok()
                && bytes_written == stub.len()
        };

        if !write_ok {
            unsafe {
                let _ = VirtualFreeEx(remote_process, remote_memory, 0, MEM_RELEASE);
                let _ = CloseHandle(remote_process);
            }
            return None;
        }

        let start_routine: unsafe extern "system" fn(*mut c_void) -> u32 =
            unsafe { core::mem::transmute(remote_code as usize) };
        let Ok(remote_thread) =
            (unsafe { CreateRemoteThread(remote_process, None, 0, Some(start_routine), None, 0, None) })
        else {
            unsafe {
                let _ = VirtualFreeEx(remote_process, remote_memory, 0, MEM_RELEASE);
                let _ = CloseHandle(remote_process);
            }
            return None;
        };

        let wait_result =
            unsafe { WaitForSingleObject(remote_thread, app_config::REMOTE_THREAD_TIMEOUT_MS) };
        unsafe {
            let _ = CloseHandle(remote_thread);
        }

        if wait_result != WAIT_OBJECT_0 {
            // Do not VirtualFreeEx while the remote thread may still be executing in it.
            unsafe {
                let _ = CloseHandle(remote_process);
            }
            return None;
        }

        let mut final_result = RemoteChunkMapResult::default();
        let mut bytes_read = 0usize;
        let read_ok = unsafe {
            ReadProcessMemory(
                remote_process,
                remote_memory,
                &mut final_result as *mut _ as *mut c_void,
                size_of::<RemoteChunkMapResult>(),
                Some(&mut bytes_read),
            )
            .is_ok()
                && bytes_read == size_of::<RemoteChunkMapResult>()
        };

        unsafe {
            let _ = VirtualFreeEx(remote_process, remote_memory, 0, MEM_RELEASE);
            let _ = CloseHandle(remote_process);
        }

        if !read_ok || final_result.status < 0 || final_result.chunk_pointer == 0 {
            if verbose {
                println!(
                    "[map] remote chunk map failed for chunk {chunk_id} status={}",
                    utility_bstk::hex(final_result.status as u64)
                );
            }
            return None;
        }

        if verbose {
            println!(
                "[map] remote chunk map succeeded for chunk {chunk_id} chunk_ptr={}",
                utility_bstk::hex(final_result.chunk_pointer)
            );
        }

        Some(final_result.chunk_pointer)
    }

    fn find_chunk_from_cache(&self, chunk_id: u32) -> Option<u64> {
        let slot = chunk_id & consts::CHUNK_CACHE_MASK;
        let slot_address = self.vm_info_value.pvm + offsets::VM_CHUNK_CACHE + (slot as u64) * 0x10;
        let cached_id = self.read_host_value::<u32>(slot_address)?;
        let chunk_pointer = self.read_host_value::<u64>(slot_address + 0x8)?;
        if cached_id != chunk_id || !is_likely_user_pointer(chunk_pointer) {
            return None;
        }
        Some(chunk_pointer)
    }

    fn find_chunk_from_tree(&self, chunk_id: u32, verbose: bool) -> Option<u64> {
        let mut node = self.read_host_value::<u64>(self.vm_info_value.pvm + offsets::VM_CHUNK_TREE_ROOT)?;
        for _ in 0..64 {
            if node == 0 {
                break;
            }
            let key = self.read_host_value::<u32>(node + offsets::CHUNK_NODE_KEY)?;
            if verbose {
                println!(
                    "[map] chunk-tree node={} key={key}",
                    utility_bstk::hex(node)
                );
            }
            if key == chunk_id {
                return Some(node);
            }
            let next_offset = if chunk_id < key {
                offsets::CHUNK_NODE_LEFT
            } else {
                offsets::CHUNK_NODE_RIGHT
            };
            node = self.read_host_value::<u64>(node + next_offset)?;
        }
        None
    }

    fn find_physical_range(&self, guest_phys: u64) -> Option<u64> {
        let slot = (guest_phys >> 20) & consts::RANGE_CACHE_MASK;
        let cache_address =
            self.vm_info_value.pvm + offsets::VM_RANGE_CACHE + slot * size_of::<u64>() as u64;
        let mut node = self.read_host_value::<u64>(cache_address)?;

        let range_contains = |candidate: u64| -> Option<bool> {
            if candidate == 0 {
                return Some(false);
            }
            let range_start = self.read_host_value::<u64>(candidate + offsets::RANGE_START)?;
            let range_size = self.read_host_value::<u64>(candidate + offsets::RANGE_SIZE)?;
            Some(guest_phys >= range_start && guest_phys - range_start < range_size)
        };

        if node != 0 && range_contains(node)? {
            return Some(node);
        }

        node = self.read_host_value::<u64>(self.vm_info_value.pvm + offsets::VM_RANGE_TREE_ROOT)?;
        for _ in 0..64 {
            if node == 0 {
                break;
            }
            let range_start = self.read_host_value::<u64>(node + offsets::RANGE_START)?;
            let range_size = self.read_host_value::<u64>(node + offsets::RANGE_SIZE)?;
            if guest_phys >= range_start && guest_phys - range_start < range_size {
                return Some(node);
            }
            let next_offset = if guest_phys < range_start {
                offsets::RANGE_LEFT
            } else {
                offsets::RANGE_RIGHT
            };
            node = self.read_host_value::<u64>(node + next_offset)?;
        }
        None
    }

    fn try_page_map_cache(&self, guest_phys: u64, verbose: bool) -> Option<u64> {
        let slot = (guest_phys >> 12) & consts::PAGE_MAP_CACHE_MASK;
        let entry_address =
            self.vm_info_value.pvm + offsets::VM_PAGE_MAP_CACHE + slot * offsets::PAGE_MAP_CACHE_STRIDE;
        let page_tag = guest_phys & consts::PAGE_MASK;

        let Some(cached_tag) = self.read_host_value::<u64>(entry_address + offsets::PAGE_MAP_CACHED_TAG) else {
            verbose_log(verbose, "[map] failed to read page-map cache entry");
            return None;
        };
        let Some(page_desc) = self.read_host_value::<u64>(entry_address + offsets::PAGE_MAP_PAGE_DESC) else {
            verbose_log(verbose, "[map] failed to read page-map cache entry");
            return None;
        };
        let Some(host_base) = self.read_host_value::<u64>(entry_address + offsets::PAGE_MAP_HOST_BASE) else {
            verbose_log(verbose, "[map] failed to read page-map cache entry");
            return None;
        };

        if verbose {
            println!(
                "[map] page-cache slot={slot} tag={} desc={} host={}",
                utility_bstk::hex(cached_tag),
                utility_bstk::hex(page_desc),
                utility_bstk::hex(host_base)
            );
        }

        if cached_tag == page_tag && is_likely_user_pointer(host_base) {
            verbose_log(verbose, "[map] page-cache hit");
            return Some(host_base | (guest_phys & consts::PAGE_OFFSET_MASK));
        }

        verbose_log(verbose, "[map] page-cache miss");
        None
    }

    fn map_physical_page_to_host_base(&self, guest_phys: u64, verbose: bool) -> Option<u64> {
        let Some(range) = self.find_physical_range(guest_phys) else {
            verbose_log(
                verbose,
                &format!(
                    "[map] no physical range found for GPA {}",
                    utility_bstk::hex(guest_phys)
                ),
            );
            return None;
        };

        let range_start = self.read_host_value::<u64>(range + offsets::RANGE_START)?;
        let page_index = (guest_phys - range_start) >> 12;
        let page_desc =
            range + offsets::RANGE_PAGE_DESC_TABLE + page_index * offsets::RANGE_PAGE_DESC_STRIDE;

        let state = self.read_host_value::<u64>(page_desc + offsets::PAGE_DESC_STATE)?;
        let info = self.read_host_value::<u32>(page_desc + offsets::PAGE_DESC_INFO)?;

        let page_class = ((state >> 51) & 0x7) as u32;
        let read_map_kind = ((state >> 48) & 0x3) as u32;
        let ram_range_mode = self
            .read_host_value::<u8>(self.vm_info_value.pvm + offsets::VM_RAM_RANGE_MODE)
            .unwrap_or(0);

        if verbose {
            println!(
                "[map] desc={} state={} info={} page_class={page_class} read_map_kind={read_map_kind} ram_range_mode={ram_range_mode}",
                utility_bstk::hex(page_desc),
                utility_bstk::hex(state),
                utility_bstk::hex(info as u64),
            );
        }

        if page_class != 2 && page_class != 3 && ram_range_mode != 0 {
            let range_host_base = self.read_host_value::<u64>(range + offsets::RANGE_HOST_BASE)?;
            if !is_likely_user_pointer(range_host_base) {
                return None;
            }
            return Some(range_host_base + ((guest_phys - range_start) & consts::PAGE_MASK));
        }

        if read_map_kind == 0 {
            return Some(self.vm_info_value.pvm + offsets::VM_DIRECT_RAM_WINDOW);
        }

        if page_class == 2 || page_class == 3 {
            let mmio_id = info >> 24;
            let mmio_page = info & 0x00FF_FFFF;

            let mmio_range = self.read_host_value::<u64>(
                self.vm_info_value.pvm
                    + offsets::VM_MMIO2_TABLE
                    + (mmio_id as u64) * size_of::<u64>() as u64,
            )?;
            if !is_likely_user_pointer(mmio_range) {
                return None;
            }

            let host_base =
                self.read_host_value::<u64>(mmio_range + offsets::MMIO_RANGE_HOST_BASE)?;
            if !is_likely_user_pointer(host_base) {
                return None;
            }

            return Some(host_base + ((mmio_page as u64) << 12));
        }

        let chunk_id = info >> 9;
        let page_in_chunk = info & 0x1FF;
        if chunk_id != 0 {
            let chunk_result = self
                .find_chunk_from_cache(chunk_id)
                .or_else(|| self.find_chunk_from_tree(chunk_id, verbose))
                .or_else(|| self.map_chunk_via_bstk_vmm(chunk_id, verbose))?;

            let chunk_host_base =
                self.read_host_value::<u64>(chunk_result + offsets::CHUNK_HOST_BASE)?;
            if !is_likely_user_pointer(chunk_host_base) {
                return None;
            }
            return Some(chunk_host_base + ((page_in_chunk as u64) << 12));
        }

        if info == 0 {
            let direct_tag =
                self.read_host_value::<u64>(self.vm_info_value.pvm + offsets::VM_DIRECT_RAM_TAG)?;
            let direct_class = page_class == 4;
            let direct_state_match = (state & consts::DIRECT_STATE_MASK_HIGH) == 0
                && (state & consts::DIRECT_STATE_MASK_LOW) == direct_tag;
            if direct_class || direct_state_match {
                return Some(self.vm_info_value.pvm + offsets::VM_DIRECT_RAM_WINDOW);
            }
        }

        None
    }

    fn map_physical_to_host(&self, guest_phys: u64, verbose: bool) -> Option<u64> {
        if let Some(cached_host_page) = self.lookup_cached_host_page(guest_phys) {
            return Some(cached_host_page | (guest_phys & consts::PAGE_OFFSET_MASK));
        }

        if let Some(page_map_result) = self.try_page_map_cache(guest_phys, verbose) {
            self.store_cached_host_page(guest_phys, page_map_result & consts::PAGE_MASK);
            return Some(page_map_result);
        }

        let page_base = self.map_physical_page_to_host_base(guest_phys, verbose)?;
        self.store_cached_host_page(guest_phys, page_base);
        Some(page_base | (guest_phys & consts::PAGE_OFFSET_MASK))
    }

    pub fn resolve_guest_physical(
        &self,
        guest_phys: u64,
        verbose: bool,
    ) -> Option<TranslationResult> {
        let host_pointer = self.map_physical_to_host(guest_phys, verbose)?;
        Some(TranslationResult {
            guest_physical: guest_phys,
            host_pointer,
        })
    }

    pub fn read_guest_physical(&self, guest_phys: u64, buffer: &mut [u8], verbose: bool) -> bool {
        if buffer.is_empty() {
            return false;
        }

        let mut copied = 0usize;
        while copied < buffer.len() {
            let current_phys = guest_phys + copied as u64;
            let chunk_size = (buffer.len() - copied)
                .min((consts::PAGE_SIZE - (current_phys & consts::PAGE_OFFSET_MASK)) as usize);

            let Some(translation) = self.resolve_guest_physical(current_phys, verbose) else {
                return false;
            };

            if !self.read_host_bytes(
                translation.host_pointer,
                &mut buffer[copied..copied + chunk_size],
            ) {
                self.invalidate_cached_host_page(current_phys);
                let Some(retry) = self.resolve_guest_physical(current_phys, verbose) else {
                    return false;
                };
                if !self.read_host_bytes(
                    retry.host_pointer,
                    &mut buffer[copied..copied + chunk_size],
                ) {
                    return false;
                }
            }

            copied += chunk_size;
        }

        true
    }

    pub fn write_guest_physical(&self, guest_phys: u64, buffer: &[u8], verbose: bool) -> bool {
        if buffer.is_empty() {
            return false;
        }

        let mut written = 0usize;
        while written < buffer.len() {
            let current_phys = guest_phys + written as u64;
            let chunk_size = (buffer.len() - written)
                .min((consts::PAGE_SIZE - (current_phys & consts::PAGE_OFFSET_MASK)) as usize);

            let Some(translation) = self.resolve_guest_physical(current_phys, verbose) else {
                return false;
            };

            if !self.write_host_bytes(
                translation.host_pointer,
                &buffer[written..written + chunk_size],
            ) {
                self.invalidate_cached_host_page(current_phys);
                let Some(retry) = self.resolve_guest_physical(current_phys, verbose) else {
                    return false;
                };
                if !self.write_host_bytes(
                    retry.host_pointer,
                    &buffer[written..written + chunk_size],
                ) {
                    return false;
                }
            }

            written += chunk_size;
        }

        true
    }

    pub fn read_guest_physical_value<T: Copy>(&self, guest_phys: u64, verbose: bool) -> Option<T> {
        let mut val = unsafe { zeroed::<T>() };
        let bytes = unsafe {
            core::slice::from_raw_parts_mut(&mut val as *mut T as *mut u8, size_of::<T>())
        };
        if self.read_guest_physical(guest_phys, bytes, verbose) {
            Some(val)
        } else {
            None
        }
    }

    pub fn read_guest_kernel(&self, kernel_va: u64, buffer: &mut [u8], verbose: bool) -> bool {
        if buffer.is_empty() {
            return false;
        }

        let mut copied = 0usize;
        while copied < buffer.len() {
            let current_va = kernel_va + copied as u64;
            let chunk_size = (buffer.len() - copied)
                .min((consts::PAGE_SIZE - (current_va & consts::PAGE_OFFSET_MASK)) as usize);

            let Some(current_phys) = utility_bstk::try_convert_kernel_virtual_to_physical(current_va)
            else {
                return false;
            };

            if !self.read_guest_physical(
                current_phys,
                &mut buffer[copied..copied + chunk_size],
                verbose,
            ) {
                return false;
            }

            copied += chunk_size;
        }

        true
    }

    pub fn write_guest_kernel(&self, kernel_va: u64, buffer: &[u8], verbose: bool) -> bool {
        if buffer.is_empty() {
            return false;
        }

        let mut written = 0usize;
        while written < buffer.len() {
            let current_va = kernel_va + written as u64;
            let chunk_size = (buffer.len() - written)
                .min((consts::PAGE_SIZE - (current_va & consts::PAGE_OFFSET_MASK)) as usize);

            let Some(current_phys) = utility_bstk::try_convert_kernel_virtual_to_physical(current_va)
            else {
                return false;
            };

            if !self.write_guest_physical(
                current_phys,
                &buffer[written..written + chunk_size],
                verbose,
            ) {
                return false;
            }

            written += chunk_size;
        }

        true
    }

    pub fn read_guest_kernel_value<T: Copy>(&self, kernel_va: u64, verbose: bool) -> Option<T> {
        let mut val = unsafe { zeroed::<T>() };
        let bytes = unsafe {
            core::slice::from_raw_parts_mut(&mut val as *mut T as *mut u8, size_of::<T>())
        };
        if self.read_guest_kernel(kernel_va, bytes, verbose) {
            Some(val)
        } else {
            None
        }
    }

    pub fn read_guest_kernel_c_string(
        &self,
        kernel_va: u64,
        max_chars: usize,
        verbose: bool,
    ) -> Option<String> {
        if kernel_va == 0 || max_chars == 0 {
            return None;
        }

        let mut output = Vec::with_capacity(max_chars);
        for index in 0..max_chars {
            let Some(ch) = self.read_guest_kernel_value::<u8>(kernel_va + index as u64, verbose)
            else {
                break;
            };
            if ch == 0 {
                break;
            }
            output.push(ch);
        }

        if output.is_empty() {
            return None;
        }

        Some(utility_bstk::sanitize_guest_string(
            String::from_utf8_lossy(&output).into_owned(),
        ))
    }

    pub fn read_guest_kernel_string(
        &self,
        kernel_va: u64,
        size: usize,
        verbose: bool,
    ) -> Option<String> {
        if kernel_va == 0 || size == 0 {
            return None;
        }
        let mut buffer = vec![0u8; size];
        if !self.read_guest_kernel(kernel_va, &mut buffer, verbose) {
            return None;
        }
        Some(utility_bstk::sanitize_guest_string(
            String::from_utf8_lossy(&buffer).into_owned(),
        ))
    }

    pub fn read_mm_cr3(&self, mm_va: u64, verbose: bool) -> Option<u64> {
        let pgd_kernel_va = self.read_guest_kernel_value::<u64>(
            mm_va + core::mem::offset_of!(kernel::GuestMmStruct, pgd) as u64,
            verbose,
        )?;
        if pgd_kernel_va == 0 {
            return None;
        }
        utility_bstk::try_convert_kernel_virtual_to_physical(pgd_kernel_va)
    }

    pub fn translate_guest_va(
        &self,
        guest_cr3: u64,
        guest_va: u64,
        verbose: bool,
    ) -> Option<u64> {
        let canonical_check = guest_va >> 47;
        if canonical_check != 0 && canonical_check != 0x1FFFF {
            return None;
        }

        if let Some(cached_page) = self.lookup_cached_physical_page(guest_cr3, guest_va) {
            return Some(cached_page | (guest_va & consts::PAGE_OFFSET_MASK));
        }

        let pml4_base = guest_cr3 & consts::LONG_MODE_PAGE_FRAME_MASK;
        let pml4e = self.read_guest_physical_value::<u64>(
            pml4_base + ((guest_va >> 39) & 0x1FF) * 8,
            verbose,
        )?;
        if (pml4e & consts::PRESENT_BIT) == 0 {
            return None;
        }

        let pdpt_base = pml4e & consts::LONG_MODE_PAGE_FRAME_MASK;
        let pdpte = self.read_guest_physical_value::<u64>(
            pdpt_base + ((guest_va >> 30) & 0x1FF) * 8,
            verbose,
        )?;
        if (pdpte & consts::PRESENT_BIT) == 0 {
            return None;
        }

        if (pdpte & consts::PAGE_SIZE_BIT) != 0 {
            let resolved = (pdpte & consts::LARGE_PAGE_1GB_MASK) | (guest_va & 0x3FFF_FFFF);
            self.store_cached_physical_page(guest_cr3, guest_va, resolved & consts::PAGE_MASK);
            return Some(resolved);
        }

        let pd_base = pdpte & consts::LONG_MODE_PAGE_FRAME_MASK;
        let pde = self.read_guest_physical_value::<u64>(
            pd_base + ((guest_va >> 21) & 0x1FF) * 8,
            verbose,
        )?;
        if (pde & consts::PRESENT_BIT) == 0 {
            return None;
        }

        if (pde & consts::PAGE_SIZE_BIT) != 0 {
            let resolved = (pde & consts::LARGE_PAGE_2MB_MASK) | (guest_va & 0x1F_FFFF);
            self.store_cached_physical_page(guest_cr3, guest_va, resolved & consts::PAGE_MASK);
            return Some(resolved);
        }

        let pt_base = pde & consts::LONG_MODE_PAGE_FRAME_MASK;
        let pte = self.read_guest_physical_value::<u64>(
            pt_base + ((guest_va >> 12) & 0x1FF) * 8,
            verbose,
        )?;
        if (pte & consts::PRESENT_BIT) == 0 {
            return None;
        }

        let resolved =
            (pte & consts::LONG_MODE_PAGE_FRAME_MASK) | (guest_va & consts::PAGE_OFFSET_MASK);
        self.store_cached_physical_page(guest_cr3, guest_va, resolved & consts::PAGE_MASK);
        Some(resolved)
    }

    pub fn read_guest_user(
        &self,
        guest_cr3: u64,
        guest_va: u64,
        buffer: &mut [u8],
        verbose: bool,
    ) -> bool {
        if buffer.is_empty() {
            return false;
        }

        let mut copied = 0usize;
        while copied < buffer.len() {
            let current_va = guest_va + copied as u64;
            let chunk_size = (buffer.len() - copied)
                .min((consts::PAGE_SIZE - (current_va & consts::PAGE_OFFSET_MASK)) as usize);
            let page_offset = current_va & consts::PAGE_OFFSET_MASK;

            if let Some(host_page) = self.lookup_cached_host_page_by_gva(guest_cr3, current_va) {
                if self.read_host_bytes(
                    host_page + page_offset,
                    &mut buffer[copied..copied + chunk_size],
                ) {
                    copied += chunk_size;
                    continue;
                }
                self.invalidate_cached_host_page_by_gva(guest_cr3, current_va);
            }

            let mut read_ok = false;
            for _ in 0..2 {
                let Some(phys) = self.translate_guest_va(guest_cr3, current_va, verbose) else {
                    self.invalidate_cached_physical_page(guest_cr3, current_va);
                    continue;
                };

                let Some(host) = self.map_physical_to_host(phys, verbose) else {
                    self.invalidate_cached_physical_page(guest_cr3, current_va);
                    self.invalidate_cached_host_page(phys);
                    continue;
                };

                if self.read_host_bytes(host, &mut buffer[copied..copied + chunk_size]) {
                    self.store_cached_host_page_by_gva(
                        guest_cr3,
                        current_va,
                        host & consts::PAGE_MASK,
                    );
                    read_ok = true;
                    break;
                }

                self.invalidate_cached_host_page_by_gva(guest_cr3, current_va);
                self.invalidate_cached_physical_page(guest_cr3, current_va);
                self.invalidate_cached_host_page(phys);
            }

            if !read_ok {
                return false;
            }
            copied += chunk_size;
        }

        true
    }

    pub fn write_guest_user(
        &self,
        guest_cr3: u64,
        guest_va: u64,
        buffer: &[u8],
        verbose: bool,
    ) -> bool {
        if buffer.is_empty() {
            return false;
        }

        let mut written = 0usize;
        while written < buffer.len() {
            let current_va = guest_va + written as u64;
            let chunk_size = (buffer.len() - written)
                .min((consts::PAGE_SIZE - (current_va & consts::PAGE_OFFSET_MASK)) as usize);
            let page_offset = current_va & consts::PAGE_OFFSET_MASK;

            if let Some(host_page) = self.lookup_cached_host_page_by_gva(guest_cr3, current_va) {
                if self.write_host_bytes(
                    host_page + page_offset,
                    &buffer[written..written + chunk_size],
                ) {
                    written += chunk_size;
                    continue;
                }
                self.invalidate_cached_host_page_by_gva(guest_cr3, current_va);
            }

            let mut write_ok = false;
            for _ in 0..2 {
                let Some(phys) = self.translate_guest_va(guest_cr3, current_va, verbose) else {
                    self.invalidate_cached_physical_page(guest_cr3, current_va);
                    continue;
                };

                let Some(host) = self.map_physical_to_host(phys, verbose) else {
                    self.invalidate_cached_physical_page(guest_cr3, current_va);
                    self.invalidate_cached_host_page(phys);
                    continue;
                };

                if self.write_host_bytes(host, &buffer[written..written + chunk_size]) {
                    self.store_cached_host_page_by_gva(
                        guest_cr3,
                        current_va,
                        host & consts::PAGE_MASK,
                    );
                    write_ok = true;
                    break;
                }

                self.invalidate_cached_host_page_by_gva(guest_cr3, current_va);
                self.invalidate_cached_physical_page(guest_cr3, current_va);
                self.invalidate_cached_host_page(phys);
            }

            if !write_ok {
                return false;
            }
            written += chunk_size;
        }

        true
    }

    pub fn read_guest_user_c_string(
        &self,
        guest_cr3: u64,
        guest_va: u64,
        max_chars: usize,
        verbose: bool,
    ) -> Option<String> {
        if guest_va == 0 || max_chars == 0 {
            return None;
        }

        let mut output = Vec::with_capacity(max_chars);
        for index in 0..max_chars {
            let mut ch = 0u8;
            if !self.read_guest_user(
                guest_cr3,
                guest_va + index as u64,
                core::slice::from_mut(&mut ch),
                verbose,
            ) {
                break;
            }
            if ch == 0 {
                break;
            }
            output.push(ch);
        }

        if output.is_empty() {
            return None;
        }

        Some(utility_bstk::sanitize_guest_string(
            String::from_utf8_lossy(&output).into_owned(),
        ))
    }

    pub fn read_gva(&self, guest_cr3: u64, guest_va: u64, buffer: &mut [u8], verbose: bool) -> bool {
        self.read_guest_user(guest_cr3, guest_va, buffer, verbose)
    }

    pub fn write_gva(&self, guest_cr3: u64, guest_va: u64, buffer: &[u8], verbose: bool) -> bool {
        self.write_guest_user(guest_cr3, guest_va, buffer, verbose)
    }
}
