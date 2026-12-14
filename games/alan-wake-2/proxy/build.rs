//! Cargo build script wiring `version.def` into the Windows MSVC `cdylib` link step.
//!
//! # Why `version.def` Is Required
//!
//! Windows PE executables and middleware DLLs can import `version.dll` functions either **by
//! name** (e.g. `GetFileVersionInfoSizeW`) or **by ordinal** (`@1` through `@17`). Rust's
//! `#[no_mangle] pub extern "system" fn` exports symbols by name, but without a module-definition
//! (`.def`) file the MSVC linker (`lld-link` / `rust-lld` under `xwin`) assigns arbitrary ordinals
//! and sets the internal PE library header from the crate target.
//!
//! Passing `/DEF:<manifest>/version.def` exclusively when `CARGO_CFG_TARGET_OS == "windows"` and
//! `CARGO_CFG_TARGET_ENV == "msvc"`:
//! 1. Pins all 17 `version.dll` exports in `src/win_proxy.rs` to their exact Windows
//!    `System32\version.dll` ordinals (`@1`..`@17`) and `LIBRARY version` header.
//! 2. Leaves Linux host builds (`cargo test --locked --workspace` and `cargo clippy --workspace`,
//!    which compile and unit-test the cross-platform `config`, `patterns`, and `view_stereo`
//!    modules) untouched without passing `/DEF:` flags to GNU `ld`.

fn main() {
    println!("cargo:rerun-if-changed=version.def");
    let msvc = std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
    if msvc {
        let def = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("version.def");
        println!("cargo:rustc-cdylib-link-arg=/DEF:{}", def.display());
    }
}
