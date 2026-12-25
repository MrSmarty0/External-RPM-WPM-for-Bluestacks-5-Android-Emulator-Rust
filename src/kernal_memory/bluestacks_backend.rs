use super::bluestacks::global_bluestacks;
use super::bstk_memory::global_bstk_memory;

pub fn setup(package_name: Option<&str>) -> bool {
    let pkg = package_name.unwrap_or("com.dts.freefiremax");
    let verbose = pkg == "com.dts.freefiremax";
    if let Ok(mut bstk) = global_bluestacks().write() {
        bstk.setup(pkg, verbose)
    } else {
        false
    }
}

pub fn shutdown() {
    if let Ok(mut bstk) = global_bluestacks().write() {
        bstk.destroy();
    }
}

pub fn is_ready() -> bool {
    let valid = global_bstk_memory()
        .read()
        .map(|m| m.is_valid())
        .unwrap_or(false);
    valid && get_cr3() != 0
}

pub fn get_cr3() -> u64 {
    global_bluestacks()
        .read()
        .map(|b| b.get_cr3())
        .unwrap_or(0)
}

pub fn get_module_base(name: &str, idx: usize) -> u64 {
    if name.is_empty() {
        return 0;
    }
    global_bluestacks()
        .read()
        .map(|b| b.get_module_base(name, idx, false))
        .unwrap_or(0)
}

pub fn read(addr: u64, buf: &mut [u8]) -> bool {
    global_bstk_memory()
        .read()
        .map(|m| m.read_bytes(addr, buf, false))
        .unwrap_or(false)
}

pub fn write(addr: u64, buf: &[u8]) -> bool {
    global_bstk_memory()
        .read()
        .map(|m| m.write_bytes(addr, buf, false))
        .unwrap_or(false)
}

pub fn clear_caches() {
    if let Ok(mem) = global_bstk_memory().read() {
        mem.clear_caches();
    }
}

pub fn read_string(addr: u64, max_len: usize, unicode: bool) -> String {
    if addr == 0 || max_len == 0 {
        return String::new();
    }

    let byte_len = if unicode { max_len * 2 } else { max_len };
    let mut buf = vec![0u8; byte_len];
    if !read(addr, &mut buf) {
        return String::new();
    }

    if !unicode {
        let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        return String::from_utf8_lossy(&buf[..end]).into_owned();
    }

    let wide: Vec<u16> = buf
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .take_while(|&w| w != 0)
        .collect();
    String::from_utf16_lossy(&wide)
}

pub fn get_detected_package() -> String {
    global_bluestacks()
        .read()
        .map(|b| b.detected_package().to_string())
        .unwrap_or_default()
}
