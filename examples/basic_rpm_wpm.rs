use bluestacks_rpm_wpm::{
    get_cr3, get_detected_package, get_module_base, raw_read, read_fast2, setup, shutdown,
    EmulatorType,
};

fn main() {
    let package = std::env::args().nth(1).unwrap_or_else(|| "auto".to_string());
    println!("[*] Attaching to BlueStacks 5 (HD-Player.exe), package={package}...");

    if !setup(EmulatorType::BlueStacks, Some(&package)) {
        eprintln!("[-] Failed to attach. Run as Administrator with BlueStacks 5 + target app open.");
        return;
    }

    println!("[+] Connected!");
    println!("    Package : {}", get_detected_package());
    println!("    CR3     : 0x{:X}", get_cr3());

    let il2cpp = get_module_base("libil2cpp.so", 1);
    println!("    libil2cpp.so : 0x{:X}", il2cpp);

    if il2cpp != 0 {
        let mut elf_hdr = [0u8; 4];
        if raw_read(il2cpp, &mut elf_hdr) {
            println!("    ELF Magic    : {:02X?}", elf_hdr);
        }
        if let Some(word) = read_fast2::<u32>(il2cpp) {
            println!("    First u32    : 0x{:08X}", word);
        }
    }

    shutdown();
    println!("[*] Cleanly detached.");
}
