//! Transparent `version.dll` proxy DLL for Alan Wake 2 (#293, SPEC M32).
//!
//! # Architectural Role in SteamOS / Proton
//!
//! Alan Wake 2 (`AlanWake2.exe`, Remedy's Northlight engine, Direct3D 12 only) has no free
//! off-the-shelf stereo injector: Geo-11 is DX11-only and UEVR is Unreal-only. Flat to 3D's
//! 1.0 route for Alan Wake 2 (SPEC M32, rulings 44 and 64) loads an in-process DLL beside
//! `AlanWake2.exe` to hook Northlight's `rend::View` camera class on alternate frames and pack
//! left/right eye views side by side into the game's 3840x1080 output frame for the Xreal One Pro
//! glasses.
//!
//! This crate (`flat3d-aw2-proxy`, built to `version.dll` via `clang-cl` + `xwin`) is the W2
//! DLL-loading foothold deployed by `crates/engine/src/injectors/aw2.rs`:
//! - `AlanWake2.exe` statically imports Windows' `version.dll`. Under Windows search order (and
//!   under Proton when `WINEDLLOVERRIDES="version=n,b"` is set), placing our `version.dll` next to
//!   `AlanWake2.exe` causes Wine's PE loader to map our DLL into the game process at startup
//!   before `mainCRTStartup` runs.
//! - On `DLL_PROCESS_ATTACH`, [`DllMain`] appends a single proof-of-load line to
//!   `flat3d-aw2-proxy.log` next to `AlanWake2.exe`.
//! - Every one of the 17 exports declared in `version.def` (`@1`..`@17`) is forwarded unchanged
//!   to the real `C:\Windows\System32\version.dll` (Wine's built-in/system `version.dll`), loaded
//!   lazily on first call. Today it installs no hooks, patches no memory, and spawns no threads.
//!
//! # Loader-Lock & ABI Invariants
//!
//! - **Never call `LoadLibraryW` inside `DllMain`**: Calling `LoadLibraryW` while holding the NT
//!   PEB loader lock can deadlock or corrupt loader state. [`REAL`] uses [`OnceLock`] so
//!   `GetSystemDirectoryW` + `LoadLibraryW` execute only when the game actually invokes a
//!   `version.dll` export after loader initialization completes.
//! - **Exact parameter counts on x64 `extern "system"`**: On Windows x64 (`fastcall`-style ABI),
//!   arguments 1..=4 pass in `rcx, rdx, r8, r9` and arguments 5+ live on the caller's stack frame.
//!   Every signature in [`forward!`] matches Microsoft's documented parameter list (including the
//!   undocumented-in-headers 4-argument `GetFileVersionInfoByHandle`) so generated prologues/tail
//!   calls never read unallocated stack slots.
#![cfg(windows)]
#![allow(non_snake_case)]

use std::ffi::c_void;
use std::io::Write;
use std::sync::OnceLock;

use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows_sys::Win32::System::Threading::GetCurrentProcessId;

/// Win32 `fdwReason` value passed to [`DllMain`] when the DLL is first mapped into a process.
const DLL_PROCESS_ATTACH: u32 = 1;

/// Filename written beside the host executable (`AlanWake2.exe`) to prove the proxy loaded.
const LOG_NAME: &str = "flat3d-aw2-proxy.log";

/// Cached `HMODULE` (stored as `usize` so it satisfies `Sync` in a `static`) of the real
/// `<SystemDirectory>\version.dll`, initialized lazily on the first forwarded export call
/// (never under `DllMain`'s loader lock).
static REAL: OnceLock<usize> = OnceLock::new();

/// Terminates the process immediately when the system `version.dll` or one of its exports cannot
/// be loaded.
///
/// A transparent forwarder sits across functions with incompatible return conventions (`BOOL`,
/// `DWORD` byte sizes, `DWORD` bitmasks) and cannot synthesize a safe fallback if Wine's own
/// `System32\version.dll` is missing or corrupt.
fn fail() -> ! {
    std::process::abort()
}

/// Loads `<SystemDirectory>\version.dll` on first use and returns its `HMODULE` as `usize`.
///
/// Queries `GetSystemDirectoryW` explicitly (`C:\windows\system32` under Proton) rather than
/// calling `LoadLibraryW("version.dll")`, which would recursively resolve back to this proxy DLL
/// in the game folder! Aborts via [`fail`] if `GetSystemDirectoryW` fails, overflows the 512-`u16`
/// buffer, or `LoadLibraryW` returns null.
fn real_module() -> usize {
    *REAL.get_or_init(|| {
        let mut path = vec![0u16; 512];
        // SAFETY: the buffer is `path.len()` UTF-16 units long and the call writes at most that.
        let n = unsafe { GetSystemDirectoryW(path.as_mut_ptr(), path.len() as u32) } as usize;
        let suffix: Vec<u16> = "\\version.dll".encode_utf16().chain([0]).collect();
        if n == 0 || n + suffix.len() > path.len() {
            fail();
        }
        path.truncate(n);
        path.extend(suffix);
        // SAFETY: `path` is a nul-terminated UTF-16 string that outlives the call.
        let module = unsafe { LoadLibraryW(path.as_ptr()) };
        if module.is_null() {
            fail();
        }
        module as usize
    })
}

/// Resolves the raw function address of NUL-terminated ASCII symbol `name` inside the real
/// system `version.dll`, aborting via [`fail`] if the symbol is absent.
///
/// Note: `version.dll` exports are called only a few times during process startup (not on the
/// per-frame render hot path), so resolving via `GetProcAddress` against the `OnceLock`-cached
/// module handle keeps static state minimal without measurable overhead.
fn resolve(name: &[u8]) -> usize {
    // SAFETY: `real_module` returns a live module handle; `name` is nul-terminated.
    match unsafe { GetProcAddress(real_module() as _, name.as_ptr()) } {
        Some(function) => function as usize,
        None => fail(),
    }
}

/// Generates `#[no_mangle] pub unsafe extern "system"` C-ABI wrapper functions for every export
/// in `version.def`, resolving and invoking the matching symbol in the system `version.dll` with
/// identical argument registers, stack layout, and return value.
macro_rules! forward {
    ($($name:ident($($arg:ident: $ty:ty),* $(,)?) -> $ret:ty;)*) => {
        $(
            #[doc = concat!("Forwards `", stringify!($name), "` to the system `version.dll`.")]
            ///
            /// # Safety
            ///
            /// The arguments are passed on unchanged, so the caller must meet the system export's contract.
            #[no_mangle]
            #[allow(clippy::too_many_arguments)]
            pub unsafe extern "system" fn $name($($arg: $ty),*) -> $ret {
                type Target = unsafe extern "system" fn($($ty),*) -> $ret;
                // SAFETY: the name matches the export, so the address has this signature.
                let target: Target = std::mem::transmute(resolve(concat!(stringify!($name), "\0").as_bytes()));
                target($($arg),*)
            }
        )*
    };
}

forward! {
    GetFileVersionInfoA(file: *const u8, handle: u32, len: u32, data: *mut c_void) -> i32;
    // Documented signature (learn.microsoft.com, GetFileVersionInfoByHandle): four
    // arguments, returns BOOL. Forwarding more words would read stack slots the caller
    // never supplied.
    GetFileVersionInfoByHandle(flags: u32, file: *mut c_void, data: *mut *mut c_void, len: *mut u32) -> i32;
    GetFileVersionInfoExA(flags: u32, file: *const u8, handle: u32, len: u32, data: *mut c_void) -> i32;
    GetFileVersionInfoExW(flags: u32, file: *const u16, handle: u32, len: u32, data: *mut c_void) -> i32;
    GetFileVersionInfoSizeA(file: *const u8, handle: *mut u32) -> u32;
    GetFileVersionInfoSizeExA(flags: u32, file: *const u8, handle: *mut u32) -> u32;
    GetFileVersionInfoSizeExW(flags: u32, file: *const u16, handle: *mut u32) -> u32;
    GetFileVersionInfoSizeW(file: *const u16, handle: *mut u32) -> u32;
    GetFileVersionInfoW(file: *const u16, handle: u32, len: u32, data: *mut c_void) -> i32;
    VerFindFileA(flags: u32, file: *mut u8, win_dir: *mut u8, app_dir: *mut u8, cur_dir: *mut u8, cur_dir_len: *mut u32, dest_dir: *mut u8, dest_dir_len: *mut u32) -> u32;
    VerFindFileW(flags: u32, file: *mut u16, win_dir: *mut u16, app_dir: *mut u16, cur_dir: *mut u16, cur_dir_len: *mut u32, dest_dir: *mut u16, dest_dir_len: *mut u32) -> u32;
    VerInstallFileA(flags: u32, src_file: *const u8, dest_file: *const u8, src_dir: *const u8, dest_dir: *const u8, cur_dir: *const u8, tmp_file: *mut u8, out_flags: *mut u32) -> u32;
    VerInstallFileW(flags: u32, src_file: *const u16, dest_file: *const u16, src_dir: *const u16, dest_dir: *const u16, cur_dir: *const u16, tmp_file: *mut u16, out_flags: *mut u32) -> u32;
    VerLanguageNameA(lang: u32, name: *mut u8, len: u32) -> u32;
    VerLanguageNameW(lang: u32, name: *mut u16, len: u32) -> u32;
    VerQueryValueA(block: *const c_void, sub_block: *const u8, buffer: *mut *mut c_void, len: *mut u32) -> i32;
    VerQueryValueW(block: *const c_void, sub_block: *const u16, buffer: *mut *mut c_void, len: *mut u32) -> i32;
}

/// Appends `"flat3d-aw2-proxy: loaded into <exe> pid <pid>\n"` to `flat3d-aw2-proxy.log` in the
/// host executable's parent directory.
///
/// # Edge Cases & Loader-Lock Note
///
/// - Best-effort and non-fatal: if `current_exe()` cannot be queried or the game directory is
///   read-only, errors are silently ignored so the game starts normally.
/// - Executed during `DLL_PROCESS_ATTACH` inside [`DllMain`]; performs only `kernel32` file append
///   and heap formatting (no `LoadLibrary`, no thread synchronization, no COM/DXGI calls). When
///   the W3–W5 camera/present hooks are added, heavy hook setup must defer past loader lock.
fn log_load() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let Some(dir) = exe.parent() else {
        return;
    };
    // SAFETY: GetCurrentProcessId has no preconditions.
    let pid = unsafe { GetCurrentProcessId() };
    let line = format!(
        "flat3d-aw2-proxy: loaded into {} pid {}\n",
        exe.display(),
        pid
    );
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(LOG_NAME))
    {
        let _ = file.write_all(line.as_bytes());
    }
}

/// Win32 DLL entry point invoked by the Windows/Wine PE loader on process/thread attach and detach.
///
/// Records a single log line on [`DLL_PROCESS_ATTACH`] (`1`) and unconditionally returns `TRUE`
/// (`1`) so process startup always continues.
#[no_mangle]
pub extern "system" fn DllMain(_module: *mut c_void, reason: u32, _reserved: *mut c_void) -> i32 {
    if reason == DLL_PROCESS_ATTACH {
        log_load();
    }
    1
}
