pub mod offsets {
    pub const LINUX_DIRECT_MAP_BASE: u64 = 0xFFFF_8880_0000_0000;
    pub const LINUX_DIRECT_MAP_END: u64 = 0xFFFF_C87F_FFFF_FFFF;
    pub const LINUX_LEGACY_DIRECT_MAP_BASE: u64 = 0xFFFF_8800_0000_0000;
    pub const LINUX_LEGACY_DIRECT_MAP_END: u64 = 0xFFFF_C7FF_FFFF_FFFF;
    pub const LINUX_KERNEL_IMAGE_BASE: u64 = 0xFFFF_FFFF_8000_0000;
    pub const LINUX_KERNEL_IMAGE_END: u64 = 0xFFFF_FFFF_FF00_0000;
}

pub mod kernel {
    pub const INIT_TASK: u64 = 0xFFFF_FFFF_8221_47C0;

    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default)]
    pub struct GuestListHead {
        pub next: u64,
        pub prev: u64,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default)]
    pub struct GuestQstr {
        pub hash: u32,
        pub len: u32,
        pub name: u64,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default)]
    pub struct GuestPath {
        pub mnt: u64,
        pub dentry: u64,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default)]
    pub struct GuestVfsMount {
        pub mnt_root: u64,
        pub mnt_sb: u64,
        pub mnt_flags: i32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default)]
    pub struct GuestMount {
        pub pad_0: [u8; 0x10],
        pub mnt_parent: u64,
        pub mnt_mountpoint: u64,
        pub mnt: GuestVfsMount,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default)]
    pub struct GuestDentry {
        pub pad_0: [u8; 0x18],
        pub d_parent: u64,
        pub d_name: GuestQstr,
        pub d_inode: u64,
        pub d_iname: [u8; 32],
        pub pad_1: [u8; 0x08],
        pub d_op: u64,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default)]
    pub struct GuestFile {
        pub pad_0: [u8; 0x10],
        pub f_path: GuestPath,
        pub f_inode: u64,
        pub f_op: u64,
        pub pad_1: [u8; 0x08],
        pub f_count: u64,
        pub f_flags: u32,
        pub f_mode: u32,
        pub pad_2: [u8; 0x10],
        pub f_pos: u64,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default)]
    pub struct GuestInode {
        pub i_mode: u16,
        pub pad_0: [u8; 0x1E],
        pub i_op: u64,
        pub i_sb: u64,
        pub pad_1: [u8; 0x10],
        pub i_ino: u64,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Debug)]
    pub struct GuestMmStruct {
        pub mmap: u64,
        pub mm_rb_root: u64,
        pub pad_0: [u8; 0x40],
        pub pgd: u64,
        pub pad_1: [u8; 0xE0],
        pub arg_start: u64,
        pub arg_end: u64,
        pub env_start: u64,
        pub env_end: u64,
        pub pad_2: [u8; 0x250],
        pub exe_file: u64,
    }

    impl Default for GuestMmStruct {
        fn default() -> Self {
            unsafe { core::mem::zeroed() }
        }
    }

    #[repr(C)]
    #[derive(Clone, Copy, Debug)]
    pub struct GuestTaskStruct {
        pub pad_0: [u8; 0x470],
        pub tasks: GuestListHead,
        pub pad_1: [u8; 0x40],
        pub mm: u64,
        pub active_mm: u64,
        pub pad_2: [u8; 0xA0],
        pub pid: u32,
        pub tgid: u32,
        pub real_parent: u64,
        pub parent: u64,
        pub pad_3: [u8; 0x188],
        pub real_cred: u64,
        pub cred: u64,
        pub comm: [u8; 16],
    }

    impl Default for GuestTaskStruct {
        fn default() -> Self {
            unsafe { core::mem::zeroed() }
        }
    }
}

pub mod utility_bstk {
    use super::offsets;

    pub fn bounded_str_len(bytes: &[u8], limit: usize) -> usize {
        let cap = bytes.len().min(limit);
        bytes[..cap].iter().position(|&b| b == 0).unwrap_or(cap)
    }

    pub fn hex(value: u64) -> String {
        format!("0x{value:X}")
    }

    pub fn hex_lower(value: u64, min_width: usize) -> String {
        if min_width == 0 {
            format!("{value:x}")
        } else {
            format!("{value:0width$x}", width = min_width)
        }
    }

    pub fn sanitize_guest_string(value: String) -> String {
        value
            .chars()
            .filter(|&c| c != '\0' && c != '\r' && c != '\n')
            .collect()
    }

    pub fn equals_case_insensitive(left: &str, right: &str) -> bool {
        left.eq_ignore_ascii_case(right)
    }

    pub fn contains_case_insensitive(haystack: &str, needle: &str) -> bool {
        if needle.is_empty() {
            return true;
        }
        if needle.len() > haystack.len() {
            return false;
        }
        let h = haystack.as_bytes();
        let n = needle.as_bytes();
        h.windows(n.len()).any(|w| w.eq_ignore_ascii_case(n))
    }

    pub fn matches_task_name(task_name: &str, package_name: &str) -> bool {
        if package_name.is_empty() {
            return true;
        }
        if equals_case_insensitive(task_name, package_name) {
            return true;
        }
        if contains_case_insensitive(task_name, package_name) {
            return true;
        }
        if task_name.len() >= 6 && contains_case_insensitive(package_name, task_name) {
            return true;
        }
        if task_name.len() == 15 && package_name.len() >= task_name.len() {
            return equals_case_insensitive(task_name, &package_name[..task_name.len()]);
        }
        if let Some(last_dot) = package_name.rfind('.') {
            if last_dot + 1 < package_name.len() {
                let leaf = &package_name[last_dot + 1..];
                if equals_case_insensitive(task_name, leaf)
                    || contains_case_insensitive(task_name, leaf)
                    || contains_case_insensitive(leaf, task_name)
                {
                    return true;
                }
            }
        }
        if package_name.len() < task_name.len() {
            return equals_case_insensitive(&task_name[..package_name.len()], package_name);
        }
        false
    }

    pub fn matches_library_name(library_name: &str, wanted_library_name: &str) -> bool {
        if wanted_library_name.is_empty() {
            return true;
        }
        if library_name.is_empty() {
            return false;
        }
        if equals_case_insensitive(library_name, wanted_library_name) {
            return true;
        }
        contains_case_insensitive(library_name, wanted_library_name)
    }

    pub fn try_convert_kernel_virtual_to_physical(kernel_va: u64) -> Option<u64> {
        if (offsets::LINUX_DIRECT_MAP_BASE..=offsets::LINUX_DIRECT_MAP_END).contains(&kernel_va) {
            return Some(kernel_va - offsets::LINUX_DIRECT_MAP_BASE);
        }
        if (offsets::LINUX_LEGACY_DIRECT_MAP_BASE..=offsets::LINUX_LEGACY_DIRECT_MAP_END)
            .contains(&kernel_va)
        {
            return Some(kernel_va - offsets::LINUX_LEGACY_DIRECT_MAP_BASE);
        }
        if (offsets::LINUX_KERNEL_IMAGE_BASE..offsets::LINUX_KERNEL_IMAGE_END).contains(&kernel_va)
        {
            return Some(kernel_va - offsets::LINUX_KERNEL_IMAGE_BASE);
        }
        None
    }

    pub fn is_likely_guest_kernel_pointer(value: u64) -> bool {
        value >= 0xFFFF_8000_0000_0000
    }
}

#[cfg(test)]
mod tests {
    use super::kernel::*;
    use super::utility_bstk::*;
    use core::mem::offset_of;

    #[test]
    fn verify_kernel_struct_offsets() {
        assert_eq!(offset_of!(GuestTaskStruct, tasks), 0x470);
        assert_eq!(offset_of!(GuestTaskStruct, mm), 0x4C0);
        assert_eq!(offset_of!(GuestTaskStruct, pid), 0x570);
        assert_eq!(offset_of!(GuestTaskStruct, tgid), 0x574);
        assert_eq!(offset_of!(GuestMmStruct, mmap), 0x0);
        assert_eq!(offset_of!(GuestMmStruct, pgd), 0x50);
        assert_eq!(offset_of!(GuestMmStruct, arg_start), 0x138);
        assert_eq!(offset_of!(GuestMmStruct, arg_end), 0x140);
        assert_eq!(offset_of!(GuestFile, f_path), 0x10);
        assert_eq!(offset_of!(GuestDentry, d_name), 0x20);
    }

    #[test]
    fn verify_kernel_va_to_pa() {
        assert_eq!(
            try_convert_kernel_virtual_to_physical(0xFFFF_8880_0010_0000),
            Some(0x0010_0000)
        );
        assert_eq!(
            try_convert_kernel_virtual_to_physical(0xFFFF_FFFF_8221_47C0),
            Some(0x0221_47C0)
        );
        assert_eq!(try_convert_kernel_virtual_to_physical(0x0000_7FFF_0000_0000), None);
    }
}
