# External RPM/WPM for BlueStacks 5 (Rust)

Pure Rust external **Read/Write Process Memory (RPM/WPM)** bridge for **BlueStacks 5 (`HD-Player.exe`)**, translating Android guest virtual addresses (`GVA -> GPA -> HVA`) across ARM32/ARM64/x86_64 guest tasks.

## Features

- Pure Rust implementation using Windows API (`windows` crate `0.58`) — zero C++ runtime dependencies
- Automatic `HD-Player.exe` discovery and guest `task_struct` / `mm_struct` / `PGD (CR3)` resolution
- Guest page-table walk (`GVA -> GPA -> HVA`) with translation caching
- Module enumeration (`get_module_base("libil2cpp.so", 1)`, `libunity.so`, etc.)
- Typed `read<T>`, `read_fast2<T>`, `write<T>`, `write_fast2<T>`, `raw_read`, `raw_write`, and `read_string`

## Project Layout

```text
bluestacks-rpm-wpm-rust/
├── Cargo.toml
├── LICENSE
├── README.md
├── examples/
│   └── basic_rpm_wpm.rs
└── src/
    ├── lib.rs
    └── kernal_memory/
        ├── app_config.rs
        ├── bluestacks.rs
        ├── bluestacks_backend.rs
        ├── bstk_memory.rs
        ├── gva_memory_bridge.rs
        ├── kernel_structs.rs
        ├── memory.rs
        ├── memory_engine.rs
        └── mod.rs
```

## Quick Start

> **Note:** Run from an **Administrator** terminal while BlueStacks 5 (`HD-Player.exe`) and an Android app are running.

```powershell
# Run unit tests (kernel struct offsets & VA->PA math)
cargo test

# Build release library + example
cargo build --release --example basic_rpm_wpm

# Run the example (auto-detect package, or pass package name as arg)
.\target\release\examples\basic_rpm_wpm.exe
.\target\release\examples\basic_rpm_wpm.exe com.dts.freefireth
```

## Library Usage

```rust
use bluestacks_rpm_wpm::{
    get_cr3, get_module_base, read_fast2, setup, shutdown, write_fast2, EmulatorType,
};

fn main() {
    if !setup(EmulatorType::BlueStacks, Some("auto")) {
        return;
    }

    let cr3 = get_cr3();
    let base = get_module_base("libil2cpp.so", 1);
    println!("CR3=0x{cr3:X} libil2cpp.so=0x{base:X}");

    if let Some(val) = read_fast2::<u32>(base) {
        println!("u32 @ base = 0x{val:08X}");
    }

    // Example write:
    // let _ = write_fast2::<u32>(target_addr, &0x12345678);

    shutdown();
}
```

## License

MIT — see [LICENSE](LICENSE).
