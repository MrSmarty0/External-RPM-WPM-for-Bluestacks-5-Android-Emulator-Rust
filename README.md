# External RPM/WPM for BlueStacks 5 (Rust)

[![Rust](https://img.shields.io/badge/rust-1.75%2B-orange.svg)](https://www.rust-lang.org/)
[![Platform](https://img.shields.io/badge/platform-Windows%20x64-blue.svg)](#prerequisites)
[![License: MIT](https://img.shields.io/badge/license-MIT-green.svg)](LICENSE)

A pure Rust external **Read/Write Process Memory (RPM/WPM)** bridge for the **BlueStacks 5 (`HD-Player.exe`)** Android emulator. It resolves Android guest processes and translates **Guest Virtual Addresses (`GVA`) → Guest Physical Addresses (`GPA`) → Host Virtual Addresses (`HVA`)** from usermode on Windows without external C/C++ runtime dependencies.

---

## Architecture

```text
+-------------------------------------------------------------------+
|  Your Rust Tool (Administrator)                                   |
|  read_fast2::<T>(gva) / write_fast2::<T>(gva, &val) / raw_read    |
+---------------------------------+---------------------------------+
                                  |
                                  v
+-------------------------------------------------------------------+
|  kernal_memory (Pure Rust)                                        |
|  1. Locate HD-Player.exe process & guest RAM regions              |
|  2. Walk Android guest task_struct / mm_struct -> PGD (CR3)       |
|  3. Translate GVA -> GPA -> HVA (cached page-table walk)          |
|  4. Read / Write guest memory via Windows API (windows 0.58)      |
+---------------------------------+---------------------------------+
                                  |
                                  v
+-------------------------------------------------------------------+
|  BlueStacks 5 Guest (Android x86_64 / ARM32 / ARM64)              |
|  libil2cpp.so / libunity.so / target package memory               |
+-------------------------------------------------------------------+
```

## Features

- **Pure Rust (`windows` 0.58)**: Zero C++ headers, zero external DLLs.
- **Automatic Guest Discovery**: Finds `HD-Player.exe`, locates the target Android package (`auto` or explicit package name), and extracts its `CR3` (PGD).
- **GVA → GPA → HVA Translation**: Full guest page-table walk with translation caching (`clear_caches()` supported).
- **Module Enumeration**: Resolve loaded `.so` base addresses inside the Android guest via `get_module_base("libil2cpp.so", 1)`.
- **Safe Typed & Raw Primitives**:
  - `read::<T>(addr)` / `read_fast2::<T>(addr) -> Option<T>` / `read_into::<T>(addr, &mut out)`
  - `write::<T>(addr, &val)` / `write_fast2::<T>(addr, &val) -> bool`
  - `raw_read(addr, &mut buf)` / `raw_write(addr, &buf)`
  - `read_string(addr, max_len, unicode)`

---

## Repository Structure

```text
External-RPM-WPM-for-Bluestacks-5-Android-Emulator-Rust/
├── Cargo.toml
├── Cargo.lock
├── LICENSE
├── README.md
├── examples/
│   └── basic_rpm_wpm.rs        # Minimal attach, CR3, module base & ELF read demo
└── src/
    ├── lib.rs                  # Public crate exports
    └── kernal_memory/
        ├── app_config.rs
        ├── bluestacks.rs       # Guest task/mm/PGD discovery & page walk
        ├── bluestacks_backend.rs
        ├── bstk_memory.rs      # BlueStacks memory interface
        ├── gva_memory_bridge.rs
        ├── kernel_structs.rs   # Linux/Android guest struct offsets + unit tests
        ├── memory.rs           # High-level RPM/WPM API
        ├── memory_engine.rs    # Host process & region scanner
        └── mod.rs
```

---

## Prerequisites

- **OS**: Windows 10 / 11 (x64)
- **Toolchain**: Rust (`stable-x86_64-pc-windows-msvc`)
- **Emulator**: BlueStacks 5 (`HD-Player.exe`) running with the target Android app open
- **Privileges**: Run compiled binaries from an **Administrator** terminal

---

## Build & Run

```powershell
# 1. Clone the repository
git clone https://github.com/MrSmarty0/External-RPM-WPM-for-Bluestacks-5-Android-Emulator-Rust.git
cd External-RPM-WPM-for-Bluestacks-5-Android-Emulator-Rust

# 2. Run unit tests (guest kernel struct offsets & VA->PA translation)
cargo test

# 3. Build release library + example binary
cargo build --release --example basic_rpm_wpm

# 4. Run as Administrator (auto-detect package, or pass package name)
.\target\release\examples\basic_rpm_wpm.exe
.\target\release\examples\basic_rpm_wpm.exe com.dts.freefireth
```

---

## Library Usage

Add to your `Cargo.toml` or copy `src/kernal_memory`:

```rust
use bluestacks_rpm_wpm::{
    get_cr3, get_detected_package, get_module_base, raw_read, read_fast2, setup, shutdown,
    write_fast2, EmulatorType,
};

fn main() {
    if !setup(EmulatorType::BlueStacks, Some("auto")) {
        eprintln!("Failed to attach to HD-Player.exe");
        return;
    }

    println!("Package : {}", get_detected_package());
    println!("CR3     : 0x{:X}", get_cr3());

    let il2cpp = get_module_base("libil2cpp.so", 1);
    println!("libil2cpp.so : 0x{:X}", il2cpp);

    if il2cpp != 0 {
        let mut magic = [0u8; 4];
        if raw_read(il2cpp, &mut magic) {
            println!("ELF header: {:02X?}", magic);
        }
        if let Some(val) = read_fast2::<u32>(il2cpp) {
            println!("First u32 : 0x{val:08X}");
        }
        // Example write:
        // let _ = write_fast2::<u32>(target_addr, &0x12345678);
    }

    shutdown();
}
```

---

## API Reference

| Function | Signature | Description |
|---|---|---|
| `setup` | `(EmulatorType, Option<&str>) -> bool` | Attach to `HD-Player.exe` and resolve guest package (`"auto"` or package ID) |
| `is_ready` | `() -> bool` | Returns `true` if bridge and CR3 are initialized |
| `get_cr3` | `() -> u64` | Returns resolved guest PGD / CR3 |
| `get_detected_package` | `() -> String` | Returns matched Android package name |
| `get_module_base` | `(&str, usize) -> u64` | Resolves guest `.so` base address (`idx = 1` for primary mapping) |
| `read_fast2` | `<T: Copy>(u64) -> Option<T>` | Safe typed guest read (`None` on invalid address / read failure) |
| `write_fast2` | `<T: Copy>(u64, &T) -> bool` | Safe typed guest write |
| `raw_read` | `(u64, &mut [u8]) -> bool` | Read arbitrary byte slice from guest VA |
| `raw_write` | `(u64, &[u8]) -> bool` | Write arbitrary byte slice to guest VA |
| `read_string` | `(u64, usize, bool) -> String` | Read UTF-8 or UTF-16 string from guest VA |
| `clear_caches` | `()` | Flush cached guest page-table / module entries |
| `shutdown` | `()` | Close handles and reset bridge state |

---

## Credits & Contributors

- **[@Xanderca](https://github.com/Xanderca)** — Original reference concept ([External-RPM-WPM-for-Bluestacks-5-Android-Emulator](https://github.com/Xanderca/External-RPM-WPM-for-Bluestacks-5-Android-Emulator))
- **[@MrSmarty0](https://github.com/MrSmarty0)** — Pure Rust port, GVA→GPA→HVA bridge & release packaging

## Disclaimer

Provided for systems engineering, emulator memory-bridge research, and interoperability testing on your own local environment.

## License

MIT — see [LICENSE](LICENSE).
