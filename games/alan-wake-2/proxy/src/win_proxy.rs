//! Windows x64 `version.dll` 17-export forwarder, `InitOnceExecuteOnce` post-loader detour
//! installer, `VK_F8` / `VK_F9` hotkey poller, and Direct3D 12 `3840x1080` Full-SBS frame-pair
//! retainer for `AlanWake2.exe` (`#293`, `#299`, `#300`, `#301`).
//!
//! # Loader-Lock, Build-Pin & ABI Safety
//!
//! - **Zero `LoadLibraryW` or code patching in `DllMain`**: `DllMain` appends only the single
//!   proof-of-load line (`flat3d-aw2-proxy: loaded into <exe> pid <pid>`) required by `W2`
//!   (`tests/load.rs`). All module resolution and Ruling-52 hook installation defer to the first
//!   forwarded `version.dll` call after NT loader initialization finishes, synchronized once via
//!   Win32 `InitOnceExecuteOnce`.
//! - **Non-target executables run untouched**: If the host executable basename is not
//!   `AlanWake2.exe` (for example `cargo test`'s `load-*.exe`), this module acts purely as a
//!   transparent `version.dll` forwarder.
//! - **SHA-256 + byte-signature refusal (`docs/hooks/epic-alan-wake-2.md`)**: Reads `AlanWake2.exe`
//!   from disk and verifies its exact size (`61,416,960` bytes), SHA-256
//!   (`09135f128c07cfa4598b22dd4754a98b2c1f4ff816bfcb1e336ecfb4462b4163`), and all 8 `verified`
//!   prologue signatures in memory before patching `.text`. Any mismatch logs the reason and falls
//!   back cleanly to flat execution.
#![allow(non_snake_case)]

use std::ffi::c_void;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows_sys::Win32::System::Threading::GetCurrentProcessId;

use crate::config::{StereoConfig, CONFIG_FILENAME};
use crate::patterns::{
    self, HookSpec, DEVICE_PRESENT_FN, RENDER_WORLD_INTERNAL, REND_VIEW_SET_VIEW_TO_WORLD,
    REND_VIEW_SET_WORLD_TO_VIEW, SET_VIEW_TO_CLIP, SWAPCHAIN_CREATE_FN, X64_ABS_JMP_LEN,
};
use crate::view_stereo::{
    enter_render_world_internal, Eye, SbsPresentPlan, StereoStateMachine, MIN_VIEW_SPAN_BYTES,
};

/// Win32 `DLL_PROCESS_ATTACH` reason code.
const DLL_PROCESS_ATTACH: u32 = 1;

/// Log filename placed beside `AlanWake2.exe`.
const LOG_NAME: &str = "flat3d-aw2-proxy.log";

/// Win32 virtual-key codes for runtime stereo mode cycling (`F8` and `F9`).
const VK_F8: i32 = 0x77;
const VK_F9: i32 = 0x78;

/// Win32 memory allocation & protection constants.
const MEM_COMMIT: u32 = 0x1000;
const MEM_RESERVE: u32 = 0x2000;
const PAGE_EXECUTE_READ: u32 = 0x20;
const PAGE_EXECUTE_READWRITE: u32 = 0x40;

#[repr(C)]
struct InitOnce {
    ptr: *mut c_void,
}

// SAFETY: Win32 `INIT_ONCE` is an opaque atomic synchronization primitive safe to share across threads.
unsafe impl Sync for InitOnce {}

type InitOnceFn = unsafe extern "system" fn(*mut InitOnce, *mut c_void, *mut *mut c_void) -> i32;

#[link(name = "kernel32")]
extern "system" {
    fn InitOnceExecuteOnce(
        init_once: *mut InitOnce,
        init_fn: InitOnceFn,
        parameter: *mut c_void,
        context: *mut *mut c_void,
    ) -> i32;
    fn VirtualAlloc(
        address: *const c_void,
        size: usize,
        allocation_type: u32,
        protect: u32,
    ) -> *mut u8;
    fn VirtualProtect(
        address: *const c_void,
        size: usize,
        new_protect: u32,
        old_protect: *mut u32,
    ) -> i32;
    fn FlushInstructionCache(process: *mut c_void, base_address: *const c_void, size: usize)
        -> i32;
    fn GetCurrentProcess() -> *mut c_void;
}

static HOOK_INIT_ONCE: InitOnce = InitOnce {
    ptr: ptr::null_mut(),
};

/// Cached `HMODULE` (as `usize`) of `<SystemDirectory>\version.dll`.
static REAL: OnceLock<usize> = OnceLock::new();

/// Directory holding the host executable and `flat3d-aw2-proxy.log`.
static LOG_DIR: OnceLock<PathBuf> = OnceLock::new();

/// Global stereo state machine protected by a `Mutex` across render and present hooks.
static STEREO_STATE: OnceLock<Mutex<StereoStateMachine>> = OnceLock::new();

/// Trampoline function pointers invoking the relocated original Northlight prologues.
static ORIG_RENDER_WORLD_INTERNAL: AtomicUsize = AtomicUsize::new(0);
static ORIG_SET_WORLD_TO_VIEW: AtomicUsize = AtomicUsize::new(0);
static ORIG_SET_VIEW_TO_WORLD: AtomicUsize = AtomicUsize::new(0);
static ORIG_SET_VIEW_TO_CLIP: AtomicUsize = AtomicUsize::new(0);
static ORIG_DEVICE_PRESENT: AtomicUsize = AtomicUsize::new(0);
static ORIG_SWAPCHAIN_CREATE: AtomicUsize = AtomicUsize::new(0);

/// Previous key-down edge state for `VK_F8` and `VK_F9`.
static PREV_F8_DOWN: AtomicBool = AtomicBool::new(false);
static PREV_F9_DOWN: AtomicBool = AtomicBool::new(false);

/// Lazily resolved `user32.dll!GetAsyncKeyState` pointer (`0` = unresolved, `1` = unavailable) so
/// `version.dll` carries zero static `user32.dll` PE import entries.
static GET_ASYNC_KEY_STATE_FN: AtomicUsize = AtomicUsize::new(0);

/// Direct3D 12 `3840x1080` Full-SBS staging retainer state protected across `Present` calls.
static D3D12_RETENTION: OnceLock<Mutex<D3d12SbsRetainer>> = OnceLock::new();

type RenderWorldInternalFn = unsafe extern "C" fn(
    this: *mut c_void,
    current_view: *mut u8,
    prev_view: *mut u8,
    dir_light: *mut c_void,
    frame_capture: *const c_void,
) -> u64;

type ViewSetMatrixFn = unsafe extern "C" fn(this: *mut u8, matrix: *const c_void) -> *mut u8;
type DevicePresentFn =
    unsafe extern "C" fn(this: *mut c_void, arg1: u64, arg2: u64, arg3: u64) -> u64;
type SwapchainCreateFn =
    unsafe extern "C" fn(this: *mut c_void, arg1: u64, arg2: u64, arg3: u64) -> u64;
type GetAsyncKeyStateFn = unsafe extern "system" fn(vkey: i32) -> i16;

fn fail() -> ! {
    std::process::abort()
}

fn log_line(msg: &str) {
    let dir = LOG_DIR.get_or_init(|| {
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .unwrap_or_else(|| PathBuf::from("."))
    });
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(LOG_NAME))
    {
        let _ = writeln!(file, "{msg}");
    }
}

fn real_module() -> usize {
    *REAL.get_or_init(|| {
        let mut path = vec![0u16; 512];
        // SAFETY: `path` has capacity `512` UTF-16 code units.
        let n = unsafe { GetSystemDirectoryW(path.as_mut_ptr(), path.len() as u32) } as usize;
        let suffix: Vec<u16> = "\\version.dll".encode_utf16().chain([0]).collect();
        if n == 0 || n + suffix.len() > path.len() {
            fail();
        }
        path.truncate(n);
        path.extend(suffix);
        // SAFETY: `path` is a valid NUL-terminated UTF-16 string.
        let module = unsafe { LoadLibraryW(path.as_ptr()) };
        if module.is_null() {
            fail();
        }
        module as usize
    })
}

fn resolve(name: &[u8]) -> usize {
    ensure_hooks_initialized();
    // SAFETY: `real_module` returns a valid `HMODULE` and `name` is NUL-terminated ASCII.
    match unsafe { GetProcAddress(real_module() as _, name.as_ptr()) } {
        Some(function) => function as usize,
        None => fail(),
    }
}

fn ensure_hooks_initialized() {
    // SAFETY: `HOOK_INIT_ONCE` is a static `INIT_ONCE` struct and `init_hooks_callback` is a pure
    // `extern "system"` callback returning `TRUE` (1).
    unsafe {
        let _ = InitOnceExecuteOnce(
            ptr::addr_of!(HOOK_INIT_ONCE).cast_mut(),
            init_hooks_callback,
            ptr::null_mut(),
            ptr::null_mut(),
        );
    }
}

unsafe extern "system" fn init_hooks_callback(
    _once: *mut InitOnce,
    _param: *mut c_void,
    _ctx: *mut *mut c_void,
) -> i32 {
    install_northlight_hooks();
    1
}

/// Reads `SizeOfImage` from a live PE64 module header in memory so signature verification slices
/// the exact mapped virtual address range safely.
unsafe fn read_pe_size_of_image(module_base: *const u8) -> Option<usize> {
    if module_base.is_null() {
        return None;
    }
    // DOS `"MZ"` magic (`0x5A4D`) and `e_lfanew` at `+0x3C`.
    let mz = u16::from_le_bytes([*module_base, *module_base.add(1)]);
    if mz != 0x5A4D {
        return None;
    }
    let lfanew = u32::from_le_bytes([
        *module_base.add(0x3c),
        *module_base.add(0x3d),
        *module_base.add(0x3e),
        *module_base.add(0x3f),
    ]) as usize;
    if lfanew > 0x1000 {
        return None;
    }
    let nt = module_base.add(lfanew);
    let pe_sig = u32::from_le_bytes([*nt, *nt.add(1), *nt.add(2), *nt.add(3)]);
    if pe_sig != 0x0000_4550 {
        return None;
    }
    // `IMAGE_NT_HEADERS64::OptionalHeader` starts at `+0x18`; `SizeOfImage` is at `+0x38` inside
    // `OptionalHeader` (`+0x50` from `nt`).
    let size_of_image =
        u32::from_le_bytes([*nt.add(0x50), *nt.add(0x51), *nt.add(0x52), *nt.add(0x53)]) as usize;
    if size_of_image < 0x10000 {
        return None;
    }
    Some(size_of_image)
}

/// Encodes a 14-byte x64 absolute indirect jump `FF 25 00 00 00 00 <u64 target_addr>`.
fn write_abs_jmp_x64(dst: &mut [u8], target_addr: usize) {
    dst[0] = 0xFF;
    dst[1] = 0x25;
    dst[2..6].fill(0x00);
    dst[6..14].copy_from_slice(&(target_addr as u64).to_le_bytes());
}

/// Installs an instruction-aligned x64 trampoline detour on `module_base + spec.rva`, returning the
/// callable trampoline address.
unsafe fn install_detour(
    module_base: *mut u8,
    spec: &HookSpec,
    detour_fn: usize,
    slab: *mut u8,
    slab_offset: &mut usize,
) -> Result<usize, String> {
    const SLAB_SIZE: usize = 4096;
    let tramp_len = spec.prologue_len + X64_ABS_JMP_LEN;
    let aligned_next = (*slab_offset + tramp_len + 15) & !15;
    if aligned_next > SLAB_SIZE {
        return Err(format!("trampoline slab exhausted on {}", spec.symbol));
    }

    let target = module_base.add(spec.rva);
    let tramp = slab.add(*slab_offset);

    // 1. Copy exact position-independent prologue bytes into trampoline, followed by an absolute
    //    jump back to `target + spec.prologue_len`.
    ptr::copy_nonoverlapping(target, tramp, spec.prologue_len);
    let resume_addr = (target as usize) + spec.prologue_len;
    let jmp_back = std::slice::from_raw_parts_mut(tramp.add(spec.prologue_len), X64_ABS_JMP_LEN);
    write_abs_jmp_x64(jmp_back, resume_addr);
    let _ = FlushInstructionCache(GetCurrentProcess(), tramp.cast(), tramp_len);

    // 2. Patch `target` with `FF 25 00 00 00 00 <detour_fn>` + trailing `0x90` NOPs up to
    //    `spec.prologue_len`.
    let mut old_protect = 0u32;
    if VirtualProtect(
        target.cast(),
        spec.prologue_len,
        PAGE_EXECUTE_READWRITE,
        &mut old_protect,
    ) == 0
    {
        return Err(format!(
            "VirtualProtect failed for {} at RVA 0x{:x}",
            spec.symbol, spec.rva
        ));
    }
    let patch = std::slice::from_raw_parts_mut(target, spec.prologue_len);
    write_abs_jmp_x64(&mut patch[..X64_ABS_JMP_LEN], detour_fn);
    patch[X64_ABS_JMP_LEN..spec.prologue_len].fill(0x90);

    let mut dummy = 0u32;
    let _ = VirtualProtect(target.cast(), spec.prologue_len, old_protect, &mut dummy);
    let _ = FlushInstructionCache(GetCurrentProcess(), target.cast(), spec.prologue_len);

    *slab_offset = aligned_next;
    Ok(tramp as usize)
}

fn load_runtime_config(exe_dir: &Path) -> StereoConfig {
    let ini_path = exe_dir.join(CONFIG_FILENAME);
    let mut cfg = match std::fs::read_to_string(&ini_path) {
        Ok(text) => StereoConfig::parse_ini(&text),
        Err(_) => StereoConfig::default(),
    };
    let env_keys = [
        "FLAT3D_AW2_ENABLED",
        "FLAT3D_AW2_IPD_MM",
        "FLAT3D_AW2_CONVERGENCE_M",
        "FLAT3D_AW2_MODE",
        "FLAT3D_AW2_SBS_WIDTH",
        "FLAT3D_AW2_SBS_HEIGHT",
    ];
    let owned: Vec<(String, String)> = env_keys
        .iter()
        .filter_map(|&k| std::env::var(k).ok().map(|v| (k.to_string(), v)))
        .collect();
    cfg.apply_env_pairs(owned.iter().map(|(k, v)| (k.as_str(), v.as_str())));
    cfg
}

fn install_northlight_hooks() {
    let Ok(exe_path) = std::env::current_exe() else {
        return;
    };
    let is_aw2 = exe_path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case(patterns::EXPECTED_EXE_NAME));
    if !is_aw2 {
        return;
    }

    let exe_dir = exe_path.parent().unwrap_or_else(|| Path::new("."));
    let config = load_runtime_config(exe_dir);
    if !config.enabled {
        log_line("flat3d-aw2-proxy: stereo disabled in flat3d-aw2.ini; running flat");
        return;
    }

    let disk_bytes = match std::fs::read(&exe_path) {
        Ok(bytes) => bytes,
        Err(err) => {
            log_line(&format!(
                "flat3d-aw2-proxy: cannot read {} for SHA-256 check ({err}); running flat",
                exe_path.display()
            ));
            return;
        }
    };

    // SAFETY: `GetModuleHandleW(null)` returns the base address of the host `.exe` image.
    let module_base = unsafe { GetModuleHandleW(ptr::null()) }.cast::<u8>();
    // SAFETY: `module_base` points to the live PE64 image of `AlanWake2.exe`.
    let Some(image_size) = (unsafe { read_pe_size_of_image(module_base) }) else {
        log_line("flat3d-aw2-proxy: could not parse PE64 SizeOfImage; running flat");
        return;
    };
    // SAFETY: `[module_base .. module_base + image_size)` is the mapped module virtual span.
    let mapped_image = unsafe { std::slice::from_raw_parts(module_base, image_size) };

    let verified = match patterns::verify_exe_and_image(&disk_bytes, mapped_image) {
        Ok(v) => v,
        Err(reason) => {
            log_line(&format!(
                "flat3d-aw2-proxy: Ruling-52 check refused hook install ({reason}); running flat"
            ));
            return;
        }
    };

    // Allocate one 4 KiB page for trampolines, write all trampolines while RWX, then tighten to RX.
    // SAFETY: `VirtualAlloc` allocates a private page in the current process.
    let slab = unsafe {
        VirtualAlloc(
            ptr::null(),
            4096,
            MEM_COMMIT | MEM_RESERVE,
            PAGE_EXECUTE_READWRITE,
        )
    };
    if slab.is_null() {
        log_line("flat3d-aw2-proxy: VirtualAlloc for trampoline slab failed; running flat");
        return;
    }

    let _ = STEREO_STATE.set(Mutex::new(StereoStateMachine::new(config.clone())));
    let _ = D3D12_RETENTION.set(Mutex::new(D3d12SbsRetainer::default()));

    let mut slab_offset = 0usize;
    // SAFETY: all 6 hook targets passed SHA-256 and exact prologue signature verification above,
    // and each `prologue_len` (`15..=19`) is instruction-aligned with zero RIP-relative operands.
    let result = unsafe {
        (|| -> Result<(), String> {
            let t_rwi = install_detour(
                module_base,
                &RENDER_WORLD_INTERNAL,
                detour_render_world_internal as *const () as usize,
                slab,
                &mut slab_offset,
            )?;
            ORIG_RENDER_WORLD_INTERNAL.store(t_rwi, Ordering::Release);

            let t_w2v = install_detour(
                module_base,
                &REND_VIEW_SET_WORLD_TO_VIEW,
                detour_set_world_to_view as *const () as usize,
                slab,
                &mut slab_offset,
            )?;
            ORIG_SET_WORLD_TO_VIEW.store(t_w2v, Ordering::Release);

            let t_v2w = install_detour(
                module_base,
                &REND_VIEW_SET_VIEW_TO_WORLD,
                detour_set_view_to_world as *const () as usize,
                slab,
                &mut slab_offset,
            )?;
            ORIG_SET_VIEW_TO_WORLD.store(t_v2w, Ordering::Release);

            let t_v2c = install_detour(
                module_base,
                &SET_VIEW_TO_CLIP,
                detour_set_view_to_clip as *const () as usize,
                slab,
                &mut slab_offset,
            )?;
            ORIG_SET_VIEW_TO_CLIP.store(t_v2c, Ordering::Release);

            let t_present = install_detour(
                module_base,
                &DEVICE_PRESENT_FN,
                detour_device_present as *const () as usize,
                slab,
                &mut slab_offset,
            )?;
            ORIG_DEVICE_PRESENT.store(t_present, Ordering::Release);

            let t_sc = install_detour(
                module_base,
                &SWAPCHAIN_CREATE_FN,
                detour_swapchain_create as *const () as usize,
                slab,
                &mut slab_offset,
            )?;
            ORIG_SWAPCHAIN_CREATE.store(t_sc, Ordering::Release);
            Ok(())
        })()
    };

    // Tighten trampoline page permissions from RWX to RX once populated.
    let mut old_slab_prot = 0u32;
    // SAFETY: `slab` is the 4096-byte page returned by `VirtualAlloc` above.
    unsafe {
        let _ = VirtualProtect(slab.cast(), 4096, PAGE_EXECUTE_READ, &mut old_slab_prot);
    }

    match result {
        Ok(()) => log_line(&format!(
            "flat3d-aw2-proxy: verified Epic {} SHA-256 {}; installed Northlight hooks (rwi=0x{:x}, w2v=0x{:x}, v2w=0x{:x}, v2c=0x{:x}, present=0x{:x}, swapchain=0x{:x}) mode={} ipd_mm={:.1} conv_m={:.2}",
            patterns::EXPECTED_EPIC_BUILD,
            patterns::EXPECTED_EXE_SHA256,
            verified.render_world_internal,
            verified.rend_view_set_world_to_view,
            verified.rend_view_set_view_to_world,
            verified.set_view_to_clip,
            verified.device_present_fn,
            verified.swapchain_create_fn,
            config.initial_mode.as_str(),
            config.ipd_mm,
            config.convergence_m,
        )),
        Err(err) => log_line(&format!("flat3d-aw2-proxy: detour install error: {err}")),
    }
}

unsafe extern "C" fn detour_render_world_internal(
    this: *mut c_void,
    current_view: *mut u8,
    prev_view: *mut u8,
    dir_light: *mut c_void,
    frame_capture: *const c_void,
) -> u64 {
    let orig_addr = ORIG_RENDER_WORLD_INTERNAL.load(Ordering::Acquire);
    let orig: RenderWorldInternalFn = std::mem::transmute(orig_addr);

    let _world_scope = enter_render_world_internal();
    let mut prev_backup = None;

    if !current_view.is_null() {
        if let Some(lock) = STEREO_STATE.get() {
            if let Ok(mut sm) = lock.lock() {
                let cur_slice = std::slice::from_raw_parts_mut(current_view, MIN_VIEW_SPAN_BYTES);
                let prev_slice = if !prev_view.is_null() && prev_view != current_view {
                    Some(std::slice::from_raw_parts_mut(
                        prev_view,
                        MIN_VIEW_SPAN_BYTES,
                    ))
                } else {
                    None
                };
                prev_backup =
                    sm.on_render_world_internal(current_view as usize, cur_slice, prev_slice);
            }
        }
    }

    let ret = orig(this, current_view, prev_view, dir_light, frame_capture);

    if let Some(backup) = prev_backup {
        if !prev_view.is_null() && prev_view != current_view {
            let prev_slice = std::slice::from_raw_parts_mut(prev_view, MIN_VIEW_SPAN_BYTES);
            backup.write_into(prev_slice);
        }
    }
    ret
}

unsafe extern "C" fn detour_set_world_to_view(this: *mut u8, matrix: *const c_void) -> *mut u8 {
    let orig: ViewSetMatrixFn = std::mem::transmute(ORIG_SET_WORLD_TO_VIEW.load(Ordering::Acquire));
    let ret = orig(this, matrix);
    if !this.is_null() {
        if let Some(lock) = STEREO_STATE.get() {
            if let Ok(mut sm) = lock.lock() {
                let slice = std::slice::from_raw_parts_mut(this, MIN_VIEW_SPAN_BYTES);
                sm.on_view_transform_setter(this as usize, slice);
            }
        }
    }
    ret
}

unsafe extern "C" fn detour_set_view_to_world(this: *mut u8, matrix: *const c_void) -> *mut u8 {
    let orig: ViewSetMatrixFn = std::mem::transmute(ORIG_SET_VIEW_TO_WORLD.load(Ordering::Acquire));
    let ret = orig(this, matrix);
    if !this.is_null() {
        if let Some(lock) = STEREO_STATE.get() {
            if let Ok(mut sm) = lock.lock() {
                let slice = std::slice::from_raw_parts_mut(this, MIN_VIEW_SPAN_BYTES);
                sm.on_view_transform_setter(this as usize, slice);
            }
        }
    }
    ret
}

unsafe extern "C" fn detour_set_view_to_clip(this: *mut u8, matrix: *const c_void) -> *mut u8 {
    let orig: ViewSetMatrixFn = std::mem::transmute(ORIG_SET_VIEW_TO_CLIP.load(Ordering::Acquire));
    let ret = orig(this, matrix);
    if !this.is_null() {
        if let Some(lock) = STEREO_STATE.get() {
            if let Ok(sm) = lock.lock() {
                let slice = std::slice::from_raw_parts_mut(this, MIN_VIEW_SPAN_BYTES);
                sm.on_view_to_clip_setter(slice);
            }
        }
    }
    ret
}

fn poll_hotkeys() {
    let fn_addr = match GET_ASYNC_KEY_STATE_FN.load(Ordering::Acquire) {
        0 => {
            let user32: Vec<u16> = "user32.dll\0".encode_utf16().collect();
            // SAFETY: `user32` is NUL-terminated UTF-16; `GetModuleHandleW` never loads new DLLs if
            // `user32.dll` is not mapped yet.
            let module = unsafe { GetModuleHandleW(user32.as_ptr()) };
            if module.is_null() {
                return;
            }
            // SAFETY: `module` is valid and symbol string is NUL-terminated ASCII.
            let resolved = unsafe { GetProcAddress(module, c"GetAsyncKeyState".as_ptr().cast()) }
                .map_or(1, |f| f as usize);
            GET_ASYNC_KEY_STATE_FN.store(resolved, Ordering::Release);
            resolved
        }
        cached => cached,
    };
    if fn_addr <= 1 {
        return;
    }
    // SAFETY: `fn_addr` is `user32.dll!GetAsyncKeyState`.
    let get_key: GetAsyncKeyStateFn = unsafe { std::mem::transmute(fn_addr) };
    // SAFETY: querying virtual key states has no memory preconditions.
    let f8_down = unsafe { (get_key(VK_F8) as u16 & 0x8000) != 0 };
    // SAFETY: querying virtual key states has no memory preconditions.
    let f9_down = unsafe { (get_key(VK_F9) as u16 & 0x8000) != 0 };

    let was_f8 = PREV_F8_DOWN.swap(f8_down, Ordering::AcqRel);
    let was_f9 = PREV_F9_DOWN.swap(f9_down, Ordering::AcqRel);

    if (f8_down && !was_f8) || (f9_down && !was_f9) {
        if let Some(lock) = STEREO_STATE.get() {
            if let Ok(mut sm) = lock.lock() {
                let next = if f8_down && !was_f8 {
                    sm.on_hotkey_f8()
                } else {
                    sm.on_hotkey_f9()
                };
                log_line(&format!(
                    "flat3d-aw2-proxy: hotkey switched ShiftMode -> {} (frame {})",
                    next.as_str(),
                    sm.frame_index()
                ));
            }
        }
    }
}

// Minimal raw DXGI / Direct3D 12 COM ABI definitions for `[[rcx]+8]` swapchain inspection and
// `[0..1920)` / `[1920..3840)` `3840x1080` Full-SBS frame-pair retention (`W4`, `#300`) with zero
// external crate dependencies.

#[repr(C)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

const IID_IDXGI_SWAP_CHAIN3: Guid = Guid {
    data1: 0x94d9_9bdb,
    data2: 0xf1f8,
    data3: 0x4ab0,
    data4: [0xb2, 0x36, 0x7d, 0xa0, 0x17, 0x0e, 0xda, 0xb1],
};

const IID_ID3D12_RESOURCE: Guid = Guid {
    data1: 0x6964_42be,
    data2: 0xa72e,
    data3: 0x4059,
    data4: [0xbc, 0x79, 0x5b, 0x5c, 0x98, 0x04, 0x0f, 0xad],
};

#[repr(C)]
struct DxgiModeDesc {
    width: u32,
    height: u32,
    refresh_num: u32,
    refresh_den: u32,
    format: u32,
    scanline_ordering: u32,
    scaling: u32,
}

#[repr(C)]
struct DxgiSampleDesc {
    count: u32,
    quality: u32,
}

#[repr(C)]
struct DxgiSwapChainDesc {
    buffer_desc: DxgiModeDesc,
    sample_desc: DxgiSampleDesc,
    buffer_usage: u32,
    buffer_count: u32,
    output_window: *mut c_void,
    windowed: i32,
    swap_effect: u32,
    flags: u32,
}

#[repr(C)]
struct IdxgiSwapChainVtbl {
    query_interface: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    set_private_data: *const c_void,
    set_private_data_interface: *const c_void,
    get_private_data: *const c_void,
    get_parent: *const c_void,
    get_device: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32,
    present: *const c_void,
    get_buffer: unsafe extern "system" fn(*mut c_void, u32, *const Guid, *mut *mut c_void) -> i32,
    set_fullscreen_state: *const c_void,
    get_fullscreen_state: *const c_void,
    get_desc: unsafe extern "system" fn(*mut c_void, *mut DxgiSwapChainDesc) -> i32,
}

#[repr(C)]
struct IdxgiSwapChain3Vtbl {
    base: [usize; 36],
    get_current_back_buffer_index: unsafe extern "system" fn(*mut c_void) -> u32,
}

#[derive(Default)]
struct D3d12SbsRetainer {
    last_swapchain: usize,
    last_width: u32,
    last_height: u32,
    last_format: u32,
    logged_sbs_active: bool,
}

/// Extracts `IDXGISwapChain*` from `[[device_util]+8]` (verified in `docs/hooks/epic-alan-wake-2.md`
/// row 7: `0x204b4e0` calls `Present` `+0x40` on `[[rcx]+8]`, below `sl.interposer.dll`) and queries
/// its live backbuffer dimensions (`3840x1080` in Xreal One Pro 3D mode vs `1920x1080` in normal).
unsafe fn query_swapchain_from_device_util(
    device_util: *mut c_void,
) -> Option<(*mut c_void, DxgiSwapChainDesc)> {
    if device_util.is_null() {
        return None;
    }
    let inner = *(device_util.cast::<*mut u8>());
    if inner.is_null() {
        return None;
    }
    let swapchain = *(inner.add(8).cast::<*mut c_void>());
    if swapchain.is_null() {
        return None;
    }
    let vtbl = *(swapchain.cast::<*const IdxgiSwapChainVtbl>());
    if vtbl.is_null() {
        return None;
    }
    let mut desc: DxgiSwapChainDesc = std::mem::zeroed();
    let hr = ((*vtbl).get_desc)(swapchain, &mut desc);
    if hr < 0 || desc.buffer_desc.width == 0 || desc.buffer_desc.height == 0 {
        return None;
    }
    Some((swapchain, desc))
}

unsafe fn record_present_retention(
    swapchain: *mut c_void,
    desc: &DxgiSwapChainDesc,
    plan: &SbsPresentPlan,
) {
    let Some(lock) = D3D12_RETENTION.get() else {
        return;
    };
    let Ok(mut ret) = lock.lock() else {
        return;
    };
    let sc_addr = swapchain as usize;
    if ret.last_swapchain != sc_addr
        || ret.last_width != desc.buffer_desc.width
        || ret.last_height != desc.buffer_desc.height
    {
        ret.last_swapchain = sc_addr;
        ret.last_width = desc.buffer_desc.width;
        ret.last_height = desc.buffer_desc.height;
        ret.last_format = desc.buffer_desc.format;
        ret.logged_sbs_active = false;
        log_line(&format!(
            "flat3d-aw2-proxy: swapchain 0x{sc_addr:x} active {}x{} fmt={} buffers={}",
            desc.buffer_desc.width,
            desc.buffer_desc.height,
            desc.buffer_desc.format,
            desc.buffer_count
        ));
    }

    if let (Some(eye), Some(ref x_range)) = (plan.rendered_eye, &plan.write_x_range) {
        // Probe `IDXGISwapChain3::GetCurrentBackBufferIndex` and `GetBuffer` on first complete
        // `3840x1080` AER pair to confirm below-Streamline D3D12 backbuffer reachability.
        if plan.pair_complete && !ret.logged_sbs_active {
            let vtbl = *(swapchain.cast::<*const IdxgiSwapChainVtbl>());
            let mut sc3: *mut c_void = ptr::null_mut();
            let mut bb_idx = 0u32;
            if ((*vtbl).query_interface)(swapchain, &IID_IDXGI_SWAP_CHAIN3, &mut sc3) >= 0
                && !sc3.is_null()
            {
                let vtbl3 = *(sc3.cast::<*const IdxgiSwapChain3Vtbl>());
                bb_idx = ((*vtbl3).get_current_back_buffer_index)(sc3);
                let sc3_base = *(sc3.cast::<*const IdxgiSwapChainVtbl>());
                ((*sc3_base).release)(sc3);
            }
            let mut res: *mut c_void = ptr::null_mut();
            let got_buf = ((*vtbl).get_buffer)(swapchain, bb_idx, &IID_ID3D12_RESOURCE, &mut res)
                >= 0
                && !res.is_null();
            if got_buf {
                let res_vtbl = *(res.cast::<*const IdxgiSwapChainVtbl>());
                ((*res_vtbl).release)(res);
            }
            ret.logged_sbs_active = true;
            let eye_tag = match eye {
                Eye::Left => "left",
                Eye::Right => "right",
            };
            log_line(&format!(
                "flat3d-aw2-proxy: AER SBS pair complete at frame {} ({}x{}, eye={} x={}..{}, d3d12_backbuffer={got_buf})",
                plan.frame_index,
                desc.buffer_desc.width,
                desc.buffer_desc.height,
                eye_tag,
                x_range.start,
                x_range.end
            ));
        }
    }
}

unsafe extern "C" fn detour_device_present(
    this: *mut c_void,
    arg1: u64,
    arg2: u64,
    arg3: u64,
) -> u64 {
    poll_hotkeys();

    let sc_info = query_swapchain_from_device_util(this);
    let (w, h) = sc_info.as_ref().map_or((3840, 1080), |(_, d)| {
        (d.buffer_desc.width, d.buffer_desc.height)
    });

    if let Some(lock) = STEREO_STATE.get() {
        if let Ok(mut sm) = lock.lock() {
            let plan = sm.on_present(w, h);
            if let Some((swapchain, ref desc)) = sc_info {
                record_present_retention(swapchain, desc, &plan);
            }
        }
    }

    let orig: DevicePresentFn = std::mem::transmute(ORIG_DEVICE_PRESENT.load(Ordering::Acquire));
    orig(this, arg1, arg2, arg3)
}

unsafe extern "C" fn detour_swapchain_create(
    this: *mut c_void,
    arg1: u64,
    arg2: u64,
    arg3: u64,
) -> u64 {
    let orig: SwapchainCreateFn =
        std::mem::transmute(ORIG_SWAPCHAIN_CREATE.load(Ordering::Acquire));
    let ret = orig(this, arg1, arg2, arg3);
    if let Some((swapchain, desc)) = query_swapchain_from_device_util(this) {
        log_line(&format!(
            "flat3d-aw2-proxy: swapchain_create -> 0x{:x} ({}x{}, buffers={}, windowed={})",
            swapchain as usize,
            desc.buffer_desc.width,
            desc.buffer_desc.height,
            desc.buffer_count,
            desc.windowed
        ));
    }
    ret
}

macro_rules! forward {
    ($($name:ident($($arg:ident: $ty:ty),* $(,)?) -> $ret:ty;)*) => {
        $(
            #[doc = concat!("Forwards `", stringify!($name), "` to the system `version.dll`.")]
            #[no_mangle]
            #[allow(clippy::too_many_arguments)]
            pub unsafe extern "system" fn $name($($arg: $ty),*) -> $ret {
                type Target = unsafe extern "system" fn($($ty),*) -> $ret;
                // SAFETY: symbol matches Microsoft's documented `version.dll` export signature.
                let target: Target = std::mem::transmute(resolve(concat!(stringify!($name), "\0").as_bytes()));
                target($($arg),*)
            }
        )*
    };
}

forward! {
    GetFileVersionInfoA(file: *const u8, handle: u32, len: u32, data: *mut c_void) -> i32;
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
/// host executable's parent directory during `DLL_PROCESS_ATTACH` (`W2`, `#293`).
fn log_load() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let Some(dir) = exe.parent() else {
        return;
    };
    let _ = LOG_DIR.set(dir.to_path_buf());
    // SAFETY: `GetCurrentProcessId` has no preconditions.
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

/// Win32 DLL entry point invoked by the Windows / Wine PE loader.
#[no_mangle]
pub extern "system" fn DllMain(_module: *mut c_void, reason: u32, _reserved: *mut c_void) -> i32 {
    if reason == DLL_PROCESS_ATTACH {
        log_load();
    }
    1
}
