<div align="center">

# External RPM/WPM for BlueStacks 5 (Rust)

**Zero-dependency, pure Rust external Read/Write Process Memory (`RPM/WPM`) bridge for BlueStacks 5 (`HD-Player.exe`).**

[![Rust](https://img.shields.io/badge/Rust-1.75%2B-dea584?style=for-the-badge&logo=rust)](https://www.rust-lang.org/)
[![Platform](https://img.shields.io/badge/Platform-Windows%20x64-0078D6?style=for-the-badge&logo=windows)](https://github.com/MrSmarty0/External-RPM-WPM-for-Bluestacks-5-Android-Emulator-Rust/releases)
[![Release](https://img.shields.io/github/v/release/MrSmarty0/External-RPM-WPM-for-Bluestacks-5-Android-Emulator-Rust?style=for-the-badge&color=5865F2)](https://github.com/MrSmarty0/External-RPM-WPM-for-Bluestacks-5-Android-Emulator-Rust/releases/latest)
[![License: MIT](https://img.shields.io/badge/License-MIT-2ea44f?style=for-the-badge)](LICENSE)

[Overview](#overview) • [How It Works](#how-it-works) • [Quick Start](#quick-start) • [Examples](#examples) • [API Reference](#api-reference) • [Troubleshooting](#troubleshooting) • [Credits](#credits--contributors)

</div>

---

## Overview

`bluestacks-rpm-wpm` is a standalone pure Rust library and CLI example for reading and writing Android guest memory inside **BlueStacks 5 (`HD-Player.exe`)** from an external Windows usermode process.

Instead of injecting a `.so` or running Frida inside the emulator, it locates guest RAM regions on the host, walks the Android guest kernel structures to recover the target app's page directory (`PGD` / `CR3`), and translates **Guest Virtual Addresses (`GVA`) → Guest Physical Addresses (`GPA`) → Host Virtual Addresses (`HVA`)**.

### Key Highlights

- **Pure Rust (`windows` `0.58`)** — no C++ SDK, no external `.dll`, no runtime dependencies.
- **Guest Virtual-to-Host Translation** — full `GVA → GPA → HVA` page-table walk with translation caching.
- **Auto Package & CR3 Resolution** — attaches to `HD-Player.exe` and resolves `"auto"` or a specific Android package (`com.dts.freefireth`, etc.).
- **Guest Module Enumeration** — resolves loaded native libraries (`libil2cpp.so`, `libunity.so`, etc.) inside the Android process.
- **Safe Ergonomic Primitives** — typed `read_fast2::<T>`, `write_fast2::<T>`, `raw_read`, `raw_write`, and `read_string`.

---

## How It Works

```text
+-------------------------------------------------------------------------+
|  1. Host Process Discovery                                              |
|     Open HD-Player.exe -> enumerate committed guest RAM mappings        |
+------------------------------------+------------------------------------+
                                     |
                                     v
+-------------------------------------------------------------------------+
|  2. Guest Kernel Walk (src/kernal_memory/bluestacks.rs)                 |
|     Locate Android init_task / task_struct list -> match package name   |
|     Extract target mm_struct -> PGD (CR3) & memory map (vm_area_struct) |
+------------------------------------+------------------------------------+
                                     |
                                     v
+-------------------------------------------------------------------------+
|  3. Address Translation (GVA -> GPA -> HVA)                             |
|     Walk guest page tables using CR3 (with translation cache)           |
|     Map Guest Physical Address (GPA) to Host Virtual Address (HVA)      |
+------------------------------------+------------------------------------+
                                     |
                                     v
+-------------------------------------------------------------------------+
|  4. External RPM / WPM                                                  |
|     read_fast2::<T>(gva) / write_fast2::<T>(gva, &val) / raw_read       |
+-------------------------------------------------------------------------+
```

---

## Repository Layout

```text
External-RPM-WPM-for-Bluestacks-5-Android-Emulator-Rust/
├── Cargo.toml                  # Crate manifest & Windows API feature flags
├── Cargo.lock                  # Reproducible dependency lockfile
├── LICENSE                     # MIT License
├── README.md                   # Documentation
├── examples/
│   └── basic_rpm_wpm.rs        # Standalone attach, CR3, module base & ELF read demo
└── src/
    ├── lib.rs                  # Public crate exports
    └── kernal_memory/
        ├── app_config.rs       # Package matching configuration
        ├── bluestacks.rs       # Guest task/mm/PGD discovery & page-table walk
        ├── bluestacks_backend.rs
        ├── bstk_memory.rs      # BlueStacks memory bridge interface
        ├── gva_memory_bridge.rs
        ├── kernel_structs.rs   # Guest kernel offsets + unit tests
        ├── memory.rs           # High-level typed & raw RPM/WPM API
        ├── memory_engine.rs    # Host process & memory region scanner
        └── mod.rs
```

---

## Quick Start

### Prerequisites

- **OS:** Windows 10 / 11 (x64)
- **Toolchain:** Rust `1.75+` (`stable-x86_64-pc-windows-msvc`)
- **Emulator:** BlueStacks 5 (`HD-Player.exe`) running with your target Android app open
- **Privileges:** **Administrator** terminal (required to open `HD-Player.exe` memory)

### Option A — Prebuilt Release Binary

Download `bluestacks-rpm-wpm-v0.1.0-windows-x64.zip` or `basic_rpm_wpm.exe` from the [Latest Release](https://github.com/MrSmarty0/External-RPM-WPM-for-Bluestacks-5-Android-Emulator-Rust/releases/latest) and run from an **Administrator** PowerShell:

```powershell
.\basic_rpm_wpm.exe
# Or specify a package explicitly:
.\basic_rpm_wpm.exe com.dts.freefireth
```

### Option B — Build from Source

```powershell
git clone https://github.com/MrSmarty0/External-RPM-WPM-for-Bluestacks-5-Android-Emulator-Rust.git
cd External-RPM-WPM-for-Bluestacks-5-Android-Emulator-Rust

# Run unit tests (guest kernel struct offsets & VA->PA math)
cargo test

# Build optimized release example
cargo build --release --example basic_rpm_wpm

# Run as Administrator
.\target\release\examples\basic_rpm_wpm.exe
```

---

## Examples

### 1. Attach, Resolve `libil2cpp.so`, and Read ELF Header

```rust
use bluestacks_rpm_wpm::{
    get_cr3, get_detected_package, get_module_base, raw_read, read_fast2, setup, shutdown,
    EmulatorType,
};

fn main() {
    if !setup(EmulatorType::BlueStacks, Some("auto")) {
        eprintln!("Failed to attach. Run as Administrator with BlueStacks 5 open.");
        return;
    }

    println!("Package      : {}", get_detected_package());
    println!("CR3          : 0x{:X}", get_cr3());

    let il2cpp = get_module_base("libil2cpp.so", 1);
    println!("libil2cpp.so : 0x{:X}", il2cpp);

    if il2cpp != 0 {
        let mut elf_magic = [0u8; 4];
        if raw_read(il2cpp, &mut elf_magic) {
            println!("ELF Magic    : {:02X?}", elf_magic); // [7F, 45, 4C, 46]
        }
        if let Some(word) = read_fast2::<u32>(il2cpp) {
            println!("First u32    : 0x{word:08X}");
        }
    }

    shutdown();
}
```

### 2. Typed Pointer Read & Memory Write

```rust
use bluestacks_rpm_wpm::{read_fast2, write_fast2};

pub fn patch_float(gva_base: u64, offset: u64, new_value: f32) -> bool {
    let target = gva_base + offset;
    if let Some(old) = read_fast2::<f32>(target) {
        println!("Old value @ 0x{target:X}: {old}");
        return write_fast2::<f32>(target, &new_value);
    }
    false
}
```

---

## API Reference

| Function | Signature | Description |
|---|---|---|
| `setup` | `(EmulatorType, Option<&str>) -> bool` | Attaches to `HD-Player.exe` and resolves guest package (`"auto"` or explicit package ID) |
| `is_ready` | `() -> bool` | Returns `true` when bridge and guest `CR3` are initialized |
| `get_cr3` | `() -> u64` | Returns the resolved guest `PGD` (`CR3`) |
| `get_detected_package` | `() -> String` | Returns the matched Android package name |
| `get_module_base` | `(&str, usize) -> u64` | Resolves guest `.so` base address (`idx = 1` for primary mapping) |
| `read` | `<T: Copy>(u64) -> T` | Typed guest read (returns zeroed `T` on failure) |
| `read_fast2` | `<T: Copy>(u64) -> Option<T>` | Safe typed guest read (`None` if address invalid or read fails) |
| `read_into` | `<T: Copy>(u64, &mut T) -> bool` | Typed guest read into caller-owned buffer |
| `write` | `<T: Copy>(u64, &T)` | Typed guest write |
| `write_fast2` | `<T: Copy>(u64, &T) -> bool` | Safe typed guest write returning `true` on success |
| `raw_read` | `(u64, &mut [u8]) -> bool` | Reads an arbitrary byte slice from guest VA |
| `raw_write` | `(u64, &[u8]) -> bool` | Writes an arbitrary byte slice to guest VA |
| `read_string` | `(u64, usize, bool) -> String` | Reads UTF-8 (`unicode = false`) or UTF-16 (`unicode = true`) string |
| `clear_caches` | `()` | Flushes cached page-table and module translations |
| `shutdown` | `()` | Closes host handles and resets bridge state |

---

## Troubleshooting

| Symptom | Cause | Fix |
|---|---|---|
| `setup()` returns `false` | Not running as Administrator or `HD-Player.exe` is closed | Launch terminal as **Administrator** while BlueStacks 5 + target app are running |
| `get_module_base("libil2cpp.so", 1)` returns `0` | App still loading or wrong package matched | Wait until the app finishes loading, or pass explicit package name to `setup()` |
| Stale reads after app restart | Cached `CR3` / page translations from previous guest PID | Call `shutdown()`, then `setup(...)` again (or `clear_caches()`) |

---

## Credits & Contributors

- **[@Xanderca](https://github.com/Xanderca)** — Original C++ BlueStacks 5 external RPM/WPM reference ([External-RPM-WPM-for-Bluestacks-5-Android-Emulator](https://github.com/Xanderca/External-RPM-WPM-for-Bluestacks-5-Android-Emulator))
- **[@MrSmarty0](https://github.com/MrSmarty0)** — Pure Rust port, `GVA → GPA → HVA` bridge, example & release packaging

---

## Disclaimer

Provided for systems engineering, emulator memory-bridge research, and interoperability testing on your own local environment.

## License

Released under the [MIT License](LICENSE).
