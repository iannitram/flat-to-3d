//! Windows x64 `version.dll` 17-export forwarder, `InitOnceExecuteOnce` post-loader detour
//! installer, `VK_F8` / `VK_F9` hotkey poller, same-frame two-real-views Full-SBS stereo renderer
//! (`W4` `#300`, ruling 78), and Coherent Gameface + `renderHUD` dual-eye HUD isolation (`W5`
//! `#301`) for `AlanWake2.exe` (`#293`, `#299`, `#300`, `#301`).
//!
//! # Loader-Lock, Build-Pin & ABI Safety
//!
//! - **Zero `LoadLibraryW` or code patching in `DllMain`**: `DllMain` appends only the single
//!   proof-of-load line (`flat3d-aw2-proxy: loaded into <exe> pid <pid>`) required by `W2`
//!   (`tests/load.rs`). All module resolution and Ruling-52 hook installation defer past NT loader
//!   initialization, synchronized once via `Once`.
//! - **Non-target executables run untouched**: If the host executable basename is not
//!   `AlanWake2.exe` (for example `cargo test`'s `load-*.exe`), this module acts purely as a
//!   transparent `version.dll` forwarder.
//! - **SHA-256 + byte-signature refusal (`docs/hooks/epic-alan-wake-2.md`)**: Reads `AlanWake2.exe`
//!   from disk and verifies its exact size (`61,416,960` bytes), SHA-256
//!   (`09135f128c07cfa4598b22dd4754a98b2c1f4ff816bfcb1e336ecfb4462b4163`), and all 12 `verified`
//!   prologue signatures (plus Present call-site and active command-list helpers) in memory before
//!   patching `.text`. Any mismatch logs the reason and falls back cleanly to flat execution.
#![allow(non_snake_case)]

use std::ffi::c_void;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, Once, OnceLock};

use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows_sys::Win32::System::Threading::GetCurrentProcessId;

use crate::config::{ShiftMode, StereoConfig, CONFIG_FILENAME};
use crate::patterns::{
    self, HookSpec, ACQUIRE_ACTIVE_CMD_LIST_RVA, COHERENT_CREATE_VIEW, COHERENT_RESIZE_VIEW,
    DEVICE_PRESENT_FN, RELEASE_ACTIVE_CMD_LIST_RVA, RENDER_HUD, RENDER_WORLD,
    RENDER_WORLD_INTERNAL, REND_VIEW_SET_VIEW_TO_WORLD, REND_VIEW_SET_WORLD_TO_VIEW,
    SET_VIEW_TO_CLIP, SWAPCHAIN_CREATE_FN, X64_ABS_JMP_LEN,
};
use crate::sbs_d3d12;
use crate::view_stereo::{
    enter_render_world_internal, Eye, FrameParamsSnapshot, StereoStateMachine,
    MIN_FRAME_PARAMS_SPAN_BYTES, MIN_VIEW_SPAN_BYTES,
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

#[link(name = "kernel32")]
extern "system" {
    fn CreateThread(
        thread_attributes: *const c_void,
        stack_size: usize,
        start_address: Option<unsafe extern "system" fn(*mut c_void) -> u32>,
        parameter: *mut c_void,
        creation_flags: u32,
        thread_id: *mut u32,
    ) -> *mut c_void;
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

static HOOK_INIT_ONCE: Once = Once::new();

/// Cached `HMODULE` (as `usize`) of `<SystemDirectory>\version.dll`.
static REAL: OnceLock<usize> = OnceLock::new();

/// Directory holding the host executable and `flat3d-aw2-proxy.log`.
static LOG_DIR: OnceLock<PathBuf> = OnceLock::new();

/// Global stereo state machine protected by a `Mutex` across render and present hooks.
static STEREO_STATE: OnceLock<Mutex<StereoStateMachine>> = OnceLock::new();

/// Trampoline function pointers invoking the relocated original Northlight prologues.
const PAGE_READWRITE: u32 = 0x04;
const IOCTL_STORAGE_QUERY_PROPERTY: u32 = 0x002D_1400;
const STORAGE_DEVICE_SEEK_PENALTY_PROPERTY: u32 = 7;
const STORAGE_DEVICE_TRIM_PROPERTY: u32 = 8;

static ORIG_DEVICE_IO_CONTROL: AtomicUsize = AtomicUsize::new(0);
static LOGGED_SSD_SPOOF: AtomicBool = AtomicBool::new(false);
static ORIG_RENDER_WORLD: AtomicUsize = AtomicUsize::new(0);
static ORIG_RENDER_HUD: AtomicUsize = AtomicUsize::new(0);
static ORIG_COHERENT_CREATE_VIEW: AtomicUsize = AtomicUsize::new(0);
static ORIG_COHERENT_RESIZE_VIEW: AtomicUsize = AtomicUsize::new(0);
static ORIG_RENDER_WORLD_INTERNAL: AtomicUsize = AtomicUsize::new(0);
static LOGGED_HUD_DUPLICATION: AtomicBool = AtomicBool::new(false);
static LOGGED_COHERENT_CLAMP: AtomicBool = AtomicBool::new(false);
static TWO_VIEW_FRAMES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static ORIG_SET_WORLD_TO_VIEW: AtomicUsize = AtomicUsize::new(0);
static ORIG_SET_VIEW_TO_WORLD: AtomicUsize = AtomicUsize::new(0);
static ORIG_SET_VIEW_TO_CLIP: AtomicUsize = AtomicUsize::new(0);
static ORIG_DEVICE_PRESENT: AtomicUsize = AtomicUsize::new(0);
static ORIG_SWAPCHAIN_CREATE: AtomicUsize = AtomicUsize::new(0);
static MODULE_BASE: AtomicUsize = AtomicUsize::new(0);
static LEFT_EYE_CAPTURED: AtomicBool = AtomicBool::new(false);
static LOGGED_STAGE2_PROBE: AtomicBool = AtomicBool::new(false);
static LOGGED_PRESENT_PROBE: AtomicBool = AtomicBool::new(false);
static FPS_WINDOW_START: OnceLock<Mutex<std::time::Instant>> = OnceLock::new();

/// Previous key-down edge state for `VK_F8` and `VK_F9`.
static PREV_F8_DOWN: AtomicBool = AtomicBool::new(false);
static PREV_F9_DOWN: AtomicBool = AtomicBool::new(false);

/// Lazily resolved `user32.dll!GetAsyncKeyState` pointer (`0` = unresolved, `1` = unavailable) so
/// `version.dll` carries zero static `user32.dll` PE import entries.
static GET_ASYNC_KEY_STATE_FN: AtomicUsize = AtomicUsize::new(0);

/// Last swapchain seen at `Present`, so changes are logged once.
static SWAPCHAIN_TRACKER: OnceLock<Mutex<SwapchainTracker>> = OnceLock::new();

type DeviceIoControlFn = unsafe extern "system" fn(
    *mut c_void,
    u32,
    *const c_void,
    u32,
    *mut c_void,
    u32,
    *mut u32,
    *mut c_void,
) -> i32;
type RenderWorldFn =
    unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void, *const c_void) -> u64;
type RenderHudFn = unsafe extern "C" fn(*mut c_void);
type CoherentCreateViewFn =
    unsafe extern "C" fn(*mut c_void, *mut c_void, u32, i32, i32, *mut c_void) -> i32;
type CoherentResizeViewFn = unsafe extern "C" fn(*mut c_void, *mut c_void, i32, i32, u32);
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

pub(crate) fn log_line(msg: &str) {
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
    HOOK_INIT_ONCE.call_once(install_northlight_hooks);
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
        "FLAT3D_AW2_RENDER_SCALE",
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

    // SAFETY: `GetModuleHandleW(null)` returns the base address of the host `.exe` image.
    let module_base = unsafe { GetModuleHandleW(ptr::null()) }.cast::<u8>();
    MODULE_BASE.store(module_base as usize, Ordering::Release);
    // SAFETY: `module_base` points to the live PE64 image of `AlanWake2.exe`.
    let Some(image_size) = (unsafe { read_pe_size_of_image(module_base) }) else {
        log_line("flat3d-aw2-proxy: could not parse PE64 SizeOfImage; running flat");
        return;
    };
    // Patch `DeviceIoControl` IAT early so Wine/Proton `Z:\` never triggers the false-positive
    // "Game Installed on HDD" warning even before the 61 MB SHA-256 read completes.
    // SAFETY: `module_base` and `image_size` describe the live PE64 image.
    unsafe {
        install_ssd_seek_penalty_iat_hook(module_base, image_size);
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
    let _ = SWAPCHAIN_TRACKER.set(Mutex::new(SwapchainTracker::default()));

    let mut slab_offset = 0usize;
    // SAFETY: all 10 detour targets passed SHA-256 and exact prologue signature verification above,
    // and each `prologue_len` (`15..=19`) is instruction-aligned with zero RIP-relative operands.
    let result = unsafe {
        (|| -> Result<(), String> {
            let t_rw = install_detour(
                module_base,
                &RENDER_WORLD,
                detour_render_world as *const () as usize,
                slab,
                &mut slab_offset,
            )?;
            ORIG_RENDER_WORLD.store(t_rw, Ordering::Release);

            let t_hud = install_detour(
                module_base,
                &RENDER_HUD,
                detour_render_hud as *const () as usize,
                slab,
                &mut slab_offset,
            )?;
            ORIG_RENDER_HUD.store(t_hud, Ordering::Release);

            let t_ccv = install_detour(
                module_base,
                &COHERENT_CREATE_VIEW,
                detour_coherent_create_view as *const () as usize,
                slab,
                &mut slab_offset,
            )?;
            ORIG_COHERENT_CREATE_VIEW.store(t_ccv, Ordering::Release);

            let t_crv = install_detour(
                module_base,
                &COHERENT_RESIZE_VIEW,
                detour_coherent_resize_view as *const () as usize,
                slab,
                &mut slab_offset,
            )?;
            ORIG_COHERENT_RESIZE_VIEW.store(t_crv, Ordering::Release);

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
            "flat3d-aw2-proxy: verified Epic {} SHA-256 {}; installed Northlight hooks (rw=0x{:x}, hud=0x{:x}, rwi=0x{:x}, w2v=0x{:x}, v2w=0x{:x}, v2c=0x{:x}, present=0x{:x}, swapchain=0x{:x}) mode={} ipd_mm={:.1} conv_m={:.2} render_scale={:.3}",
            patterns::EXPECTED_EPIC_BUILD,
            patterns::EXPECTED_EXE_SHA256,
            verified.render_world,
            verified.render_hud,
            verified.render_world_internal,
            verified.rend_view_set_world_to_view,
            verified.rend_view_set_view_to_world,
            verified.set_view_to_clip,
            verified.device_present_fn,
            verified.swapchain_create_fn,
            config.initial_mode.as_str(),
            config.ipd_mm,
            config.convergence_m,
            config.render_scale,
        )),
        Err(err) => log_line(&format!("flat3d-aw2-proxy: detour install error: {err}")),
    }
}

/// Intercepts `IOCTL_STORAGE_QUERY_PROPERTY` (`StorageDeviceSeekPenaltyProperty`) and reports
/// `IncursSeekPenalty = false` so Wine/Proton `Z:\` mounts on NVMe never trigger Alan Wake 2's
/// false-positive "Game Installed on HDD" warning.
unsafe extern "system" fn detour_device_io_control(
    h_device: *mut c_void,
    io_control_code: u32,
    in_buffer: *const c_void,
    in_buffer_size: u32,
    out_buffer: *mut c_void,
    out_buffer_size: u32,
    bytes_returned: *mut u32,
    overlapped: *mut c_void,
) -> i32 {
    if io_control_code == IOCTL_STORAGE_QUERY_PROPERTY
        && !in_buffer.is_null()
        && in_buffer_size >= 8
        && !out_buffer.is_null()
        && out_buffer_size >= 12
    {
        let property_id = ptr::read_unaligned(in_buffer.cast::<u32>());
        if property_id == STORAGE_DEVICE_SEEK_PENALTY_PROPERTY
            || property_id == STORAGE_DEVICE_TRIM_PROPERTY
        {
            #[repr(C)]
            #[derive(Clone, Copy)]
            struct StorageBoolDescriptor {
                version: u32,
                size: u32,
                flag: u8,
                _pad: [u8; 3],
            }
            // `StorageDeviceSeekPenaltyProperty` (7): `IncursSeekPenalty = 0` (no seek penalty).
            // `StorageDeviceTrimProperty` (8): `TrimEnabled = 1` (SSD/NVMe TRIM supported).
            let desc = StorageBoolDescriptor {
                version: 12,
                size: 12,
                flag: u8::from(property_id == STORAGE_DEVICE_TRIM_PROPERTY),
                _pad: [0; 3],
            };
            ptr::write_unaligned(out_buffer.cast::<StorageBoolDescriptor>(), desc);
            if !bytes_returned.is_null() {
                ptr::write_unaligned(bytes_returned, 12);
            }
            if !LOGGED_SSD_SPOOF.swap(true, Ordering::AcqRel) {
                log_line(&format!(
                    "flat3d-aw2-proxy: reported SSD/NVMe descriptor (property_id={}, flag={}) for IOCTL_STORAGE_QUERY_PROPERTY",
                    property_id, desc.flag
                ));
            }
            return 1;
        }
    }
    let orig_addr = ORIG_DEVICE_IO_CONTROL.load(Ordering::Acquire);
    if orig_addr == 0 {
        return 0;
    }
    let orig: DeviceIoControlFn = std::mem::transmute(orig_addr);
    orig(
        h_device,
        io_control_code,
        in_buffer,
        in_buffer_size,
        out_buffer,
        out_buffer_size,
        bytes_returned,
        overlapped,
    )
}

/// Walks `AlanWake2.exe`'s PE64 import directory and patches `KERNEL32.dll!DeviceIoControl` to
/// [`detour_device_io_control`].
unsafe fn install_ssd_seek_penalty_iat_hook(module_base: *mut u8, image_size: usize) {
    if module_base.is_null() || image_size < 0x1000 {
        return;
    }
    let lfanew = ptr::read_unaligned(module_base.add(0x3c).cast::<u32>()) as usize;
    if lfanew + 0x98 > image_size {
        return;
    }
    // `IMAGE_DIRECTORY_ENTRY_IMPORT` is DataDirectory[1] at OptionalHeader+0x78 (`nt + 0x90`).
    let import_rva = ptr::read_unaligned(module_base.add(lfanew + 0x90).cast::<u32>()) as usize;
    if import_rva == 0 || import_rva + 20 > image_size {
        return;
    }
    let mut desc_off = import_rva;
    while desc_off + 20 <= image_size {
        let orig_first_thunk =
            ptr::read_unaligned(module_base.add(desc_off).cast::<u32>()) as usize;
        let name_rva = ptr::read_unaligned(module_base.add(desc_off + 12).cast::<u32>()) as usize;
        let first_thunk =
            ptr::read_unaligned(module_base.add(desc_off + 16).cast::<u32>()) as usize;
        if orig_first_thunk == 0 && name_rva == 0 && first_thunk == 0 {
            break;
        }
        desc_off += 20;
        if name_rva == 0 || name_rva >= image_size || first_thunk == 0 || first_thunk >= image_size
        {
            continue;
        }
        let dll_name = std::ffi::CStr::from_ptr(module_base.add(name_rva).cast()).to_string_lossy();
        if !dll_name.eq_ignore_ascii_case("kernel32.dll") {
            continue;
        }
        let mut oft = if orig_first_thunk != 0 {
            orig_first_thunk
        } else {
            first_thunk
        };
        let mut ft = first_thunk;
        while oft + 8 <= image_size && ft + 8 <= image_size {
            let thunk = ptr::read_unaligned(module_base.add(oft).cast::<u64>());
            if thunk == 0 {
                break;
            }
            // Skip ordinal imports (bit 63 set).
            if (thunk & (1u64 << 63)) == 0 {
                let ibn_rva = thunk as usize;
                if ibn_rva + 2 < image_size {
                    let fn_name = std::ffi::CStr::from_ptr(module_base.add(ibn_rva + 2).cast())
                        .to_string_lossy();
                    if fn_name == "DeviceIoControl" {
                        let slot = module_base.add(ft).cast::<usize>();
                        let mut old_prot = 0u32;
                        if VirtualProtect(slot.cast(), 8, PAGE_READWRITE, &mut old_prot) != 0 {
                            let orig = ptr::read(slot);
                            ORIG_DEVICE_IO_CONTROL.store(orig, Ordering::Release);
                            ptr::write(slot, detour_device_io_control as *const () as usize);
                            let mut tmp = 0u32;
                            let _ = VirtualProtect(slot.cast(), 8, old_prot, &mut tmp);
                            log_line(
                                "flat3d-aw2-proxy: installed DeviceIoControl SSD seek-penalty IAT hook",
                            );
                        }
                        return;
                    }
                }
            }
            oft += 8;
            ft += 8;
        }
    }
}

#[repr(C)]
struct D3d12ResourceDesc {
    dimension: u32,
    alignment: u64,
    width: u64,
    height: u32,
    depth_or_array_size: u16,
    mip_levels: u16,
    format: u32,
    sample_count: u32,
    sample_quality: u32,
    layout: u32,
    flags: u32,
}

unsafe fn query_d3d12_resource_desc(res: *mut c_void) -> Option<(u64, u32, u32)> {
    if res.is_null() {
        return None;
    }
    let vtbl = *(res.cast::<*const usize>());
    if vtbl.is_null() {
        return None;
    }
    // `ID3D12Resource::GetDesc` is vtable slot 10 (`+0x50`); MSVC x64 passes sret in `rdx`.
    type GetDescFn =
        unsafe extern "system" fn(*mut c_void, *mut D3d12ResourceDesc) -> *mut D3d12ResourceDesc;
    let get_desc: GetDescFn = std::mem::transmute(*vtbl.add(10));
    let mut desc: D3d12ResourceDesc = std::mem::zeroed();
    let _ = get_desc(res, &mut desc);
    Some((desc.width, desc.height, desc.format))
}

unsafe fn read_tex_res_and_state(tex: *const u8) -> (*mut c_void, u32) {
    if tex.is_null() {
        return (ptr::null_mut(), u32::MAX);
    }
    let res = *(tex.add(0x70).cast::<*mut c_void>());
    let state_ptr = *(tex.add(0x40).cast::<*const u8>());
    let tracker = if !state_ptr.is_null() {
        state_ptr
    } else {
        tex.add(0x30)
    };
    let state = *(tracker.add(0x18).cast::<u32>());
    (res, state)
}

unsafe fn with_active_cmd_list<R>(base: *const u8, f: impl FnOnce(*mut c_void) -> R) -> Option<R> {
    if base.is_null() {
        return None;
    }
    #[repr(C)]
    struct CmdListGuard {
        lock: *mut c_void,
        list: *mut c_void,
    }
    type AcquireFn = unsafe extern "C" fn(*mut CmdListGuard) -> *mut CmdListGuard;
    type ReleaseFn = unsafe extern "C" fn(*mut CmdListGuard);
    let acquire: AcquireFn = std::mem::transmute(base.add(ACQUIRE_ACTIVE_CMD_LIST_RVA));
    let release: ReleaseFn = std::mem::transmute(base.add(RELEASE_ACTIVE_CMD_LIST_RVA));
    let mut guard = CmdListGuard {
        lock: ptr::null_mut(),
        list: ptr::null_mut(),
    };
    let _ = acquire(&mut guard);
    let res = if !guard.list.is_null() {
        Some(f(guard.list))
    } else {
        None
    };
    release(&mut guard);
    res
}

unsafe fn probe_cmd_list(base: *const u8) -> *mut c_void {
    with_active_cmd_list(base, |list| list).unwrap_or(ptr::null_mut())
}

unsafe fn log_stage2_probe(renderer: *mut c_void, frame_params: *mut c_void) {
    let base = MODULE_BASE.load(Ordering::Acquire) as *const u8;
    if base.is_null() || renderer.is_null() {
        return;
    }
    let sc_w = *(base.add(0x3ae4680).cast::<u32>());
    let sc_h = *(base.add(0x3ae4684).cast::<u32>());
    let vp_x = *(base.add(0x3ae4688).cast::<u32>());
    let vp_y = *(base.add(0x3ae468c).cast::<u32>());
    let ren_w = *(base.add(0x3ae46a0).cast::<u32>());
    let ren_h = *(base.add(0x3ae46a4).cast::<u32>());
    let out_w = *(base.add(0x3ae46b8).cast::<u32>());
    let out_h = *(base.add(0x3ae46bc).cast::<u32>());
    let aa_next = *(base.add(0x38a6fa4).cast::<u32>());
    let aa_cur = *(base.add(0x38a6fa8).cast::<u32>());

    let r = renderer.cast::<u8>();
    let this_ren_w = *(r.add(0x678).cast::<u32>());
    let this_ren_h = *(r.add(0x67c).cast::<u32>());
    let holder = *(r.add(0x48).cast::<*const u8>());
    let (bb_idx, h_w, h_h, bb_res, bb_state, bb_desc) = if !holder.is_null() {
        let idx = *(holder.add(0x38).cast::<i32>());
        let hw = *(holder.add(0x40).cast::<u32>());
        let hh = *(holder.add(0x44).cast::<u32>());
        let tex = if (0..3).contains(&idx) {
            *(holder.add(0x8 + (idx as usize) * 8).cast::<*const u8>())
        } else {
            ptr::null()
        };
        let (res, st) = read_tex_res_and_state(tex);
        let desc = query_d3d12_resource_desc(res).unwrap_or((0, 0, 0));
        (idx, hw, hh, res as usize, st, desc)
    } else {
        (-1, 0, 0, 0, u32::MAX, (0, 0, 0))
    };

    let created_rt = *(r.add(0x448).cast::<*const *const u8>());
    let (cr_res, cr_state, cr_desc) = if !created_rt.is_null() {
        let tex = *created_rt;
        let (res, st) = read_tex_res_and_state(tex);
        let desc = query_d3d12_resource_desc(res).unwrap_or((0, 0, 0));
        (res as usize, st, desc)
    } else {
        (0, u32::MAX, (0, 0, 0))
    };

    let queue_mgr = *(base.add(0x38a6ce0).cast::<*const u8>());
    let queue = if !queue_mgr.is_null() {
        *(queue_mgr.add(0x10).cast::<usize>())
    } else {
        0
    };
    let cmd_list = probe_cmd_list(base) as usize;
    let (p00, p11, p20, p23) = if !frame_params.is_null() {
        let p = frame_params.cast::<u8>().add(0xd0).cast::<f64>();
        (*p.add(0), *p.add(5), *p.add(8), *p.add(11))
    } else {
        (0.0, 0.0, 0.0, 0.0)
    };
    log_line(&format!(
        "flat3d-aw2-proxy: STAGE2-PROBE sc={}x{} vp=({},{}) out={}x{} ren={}x{} this_ren={}x{} aa={}/{} proj=({:.4},{:.4},{:.4},{:.1}) holder_idx={} holder_wh={}x{} bb=0x{:x}({}x{} fmt={} st=0x{:x}) created_rt=0x{:x}(res=0x{:x} {}x{} fmt={} st=0x{:x}) queue=0x{:x} cmd_list=0x{:x}",
        sc_w, sc_h, vp_x, vp_y, out_w, out_h, ren_w, ren_h, this_ren_w, this_ren_h, aa_next, aa_cur,
        p00, p11, p20, p23,
        bb_idx, h_w, h_h, bb_res, bb_desc.0, bb_desc.1, bb_desc.2, bb_state,
        created_rt as usize, cr_res, cr_desc.0, cr_desc.1, cr_desc.2, cr_state,
        queue, cmd_list
    ));
}

unsafe fn log_present_probe(holder: *mut c_void) {
    let base = MODULE_BASE.load(Ordering::Acquire) as *const u8;
    if base.is_null() || holder.is_null() {
        return;
    }
    let h = holder.cast::<u8>();
    let idx = *(h.add(0x38).cast::<i32>());
    let tex = if (0..3).contains(&idx) {
        *(h.add(0x8 + (idx as usize) * 8).cast::<*const u8>())
    } else {
        ptr::null()
    };
    let (res, st) = read_tex_res_and_state(tex);
    let desc = query_d3d12_resource_desc(res).unwrap_or((0, 0, 0));
    let cmd_list = probe_cmd_list(base) as usize;
    log_line(&format!(
        "flat3d-aw2-proxy: PRESENT-PROBE idx={} bb=0x{:x}({}x{} fmt={} st=0x{:x}) cmd_list=0x{:x}",
        idx, res as usize, desc.0, desc.1, desc.2, st, cmd_list
    ));
}

unsafe extern "C" fn detour_render_world(
    this: *mut c_void,
    frame_params: *mut c_void,
    dir_light: *mut c_void,
    frame_capture: *const c_void,
) -> u64 {
    let orig_addr = ORIG_RENDER_WORLD.load(Ordering::Acquire);
    let orig: RenderWorldFn = std::mem::transmute(orig_addr);

    let stereo_params = STEREO_STATE
        .get()
        .and_then(|lock| lock.lock().ok())
        .and_then(|sm| {
            if sm.config().enabled && sm.mode() == ShiftMode::TwoView {
                Some((
                    sm.config().ipd_meters(),
                    sm.config().convergence_m,
                    sm.config().scaled_eye_render_size(1920, 1080),
                ))
            } else {
                None
            }
        });

    let Some((ipd_m, conv_m, _)) = stereo_params else {
        return orig(this, frame_params, dir_light, frame_capture);
    };

    let base = MODULE_BASE.load(Ordering::Acquire) as *mut u8;
    let mut sbs_active = false;
    if !base.is_null() && !this.is_null() {
        let sc_w = *(base.add(0x3ae4680).cast::<u32>());
        let sc_h = *(base.add(0x3ae4684).cast::<u32>());
        if sc_w >= 3840 && sc_h >= 1080 {
            sbs_active = true;
            let eye_w = sc_w / 2;
            let eye_h = sc_h;
            let (target_ren_w, target_ren_h) = STEREO_STATE
                .get()
                .and_then(|lock| lock.lock().ok())
                .map_or((eye_w, eye_h), |sm| {
                    sm.config().scaled_eye_render_size(eye_w, eye_h)
                });
            // Render each eye at half swapchain width (1920x1080) and position `endOfFrame` on the
            // right half [1920..3840) so Left can be blitted cleanly into [0..1920) at Present.
            *(base.add(0x3ae46b8).cast::<u32>()) = eye_w;
            *(base.add(0x3ae46bc).cast::<u32>()) = eye_h;
            *(base.add(0x3ae4688).cast::<u32>()) = eye_w;
            *(base.add(0x3ae468c).cast::<u32>()) = 0;

            let ren_w_ptr = this.cast::<u8>().add(0x678).cast::<u32>();
            let ren_h_ptr = this.cast::<u8>().add(0x67c).cast::<u32>();
            if *ren_w_ptr != target_ren_w || *ren_h_ptr != target_ren_h {
                *ren_w_ptr = target_ren_w;
                *ren_h_ptr = target_ren_h;
            }
        }
    }
    // Only run the two-view stereo pass when the swapchain is in Full-SBS 3D mode (`>= 3840x1080`)
    // so launching on a flat `1920x1080` monitor stays flat at full single-view frame rate.
    if !sbs_active {
        return orig(this, frame_params, dir_light, frame_capture);
    }

    let frame_params_backup = if !frame_params.is_null() {
        let fp_slice =
            std::slice::from_raw_parts(frame_params.cast::<u8>(), MIN_FRAME_PARAMS_SPAN_BYTES);
        FrameParamsSnapshot::read_from(fp_slice)
    } else {
        None
    };

    // W4 (#300, ruling 78): render both real views (Eye::Left then Eye::Right) in the same frame.
    // Shift `frame_params` directly before each `orig(renderWorld)` call so the local jittered
    // view builder, GPU shader constants (`0x21bff70`), upscaler constants (`0x2028b70`),
    // and `renderWorldInternal` all receive the true Left/Right stereo eye camera.
    //
    // Signal Northlight's camera-cut / temporal-reset flag (`0x38a4962`) before each eye so
    // shared single-context temporal passes (FSR3, volumetric fog, SDF GI, SSR) never blend
    // `Eye::Left`'s history buffer onto `Eye::Right` (which smears background foliage into a flat
    // `dx = 0` wall with horizontal streaks).
    let reset_flag_ptr = if !base.is_null() {
        Some(base.add(0x38a4962))
    } else {
        None
    };
    let saved_reset_flag = reset_flag_ptr.map(|p| *p);
    if let Some(p) = reset_flag_ptr {
        *p = 1;
    }

    let mut left_shear = None;
    if let Some(ref snap) = frame_params_backup {
        let fp_slice =
            std::slice::from_raw_parts_mut(frame_params.cast::<u8>(), MIN_FRAME_PARAMS_SPAN_BYTES);
        left_shear = snap.write_eye_shifted_into(fp_slice, Eye::Left, ipd_m, conv_m, sbs_active);
    }
    if let Some(lock) = STEREO_STATE.get() {
        if let Ok(mut sm) = lock.lock() {
            sm.set_two_view_eye(Some(Eye::Left));
        }
    }
    let _left_ret = orig(this, frame_params, dir_light, frame_capture);

    if !LOGGED_STAGE2_PROBE.swap(true, Ordering::AcqRel) {
        log_stage2_probe(this, frame_params);
        if let Some(ref snap) = frame_params_backup {
            let l_vp =
                std::slice::from_raw_parts(frame_params.cast::<u8>().add(0xb8).cast::<f64>(), 3);
            log_line(&format!(
                "flat3d-aw2-proxy: STEREO-SHIFT left_shear={left_shear:?} center_vp=({:.4},{:.4},{:.4}) left_vp=({:.4},{:.4},{:.4}) ipd_m={:.4} conv_m={:.2}",
                snap.view_to_world[9],
                snap.view_to_world[10],
                snap.view_to_world[11],
                l_vp[0],
                l_vp[1],
                l_vp[2],
                ipd_m,
                conv_m
            ));
        }
    }

    if sbs_active && !this.is_null() && !base.is_null() {
        let created_rt = *(this.cast::<u8>().add(0x448).cast::<*const *const u8>());
        if !created_rt.is_null() {
            let tex = *created_rt;
            let (res, st) = read_tex_res_and_state(tex);
            let ok = with_active_cmd_list(base, |cmd_list| {
                sbs_d3d12::capture_left_eye(cmd_list, res, st)
            })
            .unwrap_or(false);
            LEFT_EYE_CAPTURED.store(ok, Ordering::Release);
        }
    }

    if let Some(p) = reset_flag_ptr {
        *p = 1;
    }
    if let Some(ref snap) = frame_params_backup {
        let fp_slice =
            std::slice::from_raw_parts_mut(frame_params.cast::<u8>(), MIN_FRAME_PARAMS_SPAN_BYTES);
        let _ = snap.write_eye_shifted_into(fp_slice, Eye::Right, ipd_m, conv_m, sbs_active);
    }
    if let Some(lock) = STEREO_STATE.get() {
        if let Ok(mut sm) = lock.lock() {
            sm.set_two_view_eye(Some(Eye::Right));
        }
    }
    let right_ret = orig(this, frame_params, dir_light, frame_capture);

    if let (Some(p), Some(orig_flag)) = (reset_flag_ptr, saved_reset_flag) {
        *p = orig_flag;
    }

    if let Some(ref snap) = frame_params_backup {
        let fp_slice =
            std::slice::from_raw_parts_mut(frame_params.cast::<u8>(), MIN_FRAME_PARAMS_SPAN_BYTES);
        let _ = snap.write_into(fp_slice);
    }

    if let Some(lock) = STEREO_STATE.get() {
        if let Ok(mut sm) = lock.lock() {
            sm.set_two_view_eye(None);
        }
    }
    let frames = TWO_VIEW_FRAMES.fetch_add(1, Ordering::Relaxed) + 1;
    let start_lock = FPS_WINDOW_START.get_or_init(|| Mutex::new(std::time::Instant::now()));
    if frames == 1 {
        if let Ok(mut t) = start_lock.lock() {
            *t = std::time::Instant::now();
        }
        let sdr_gamma = if !base.is_null() {
            *(base.add(0x3755788).cast::<f32>())
        } else {
            0.0
        };
        log_line(&format!(
            "flat3d-aw2-proxy: W4 two-view renderWorld frame=1 (L+R rendered in same frame, sbs={sbs_active}, sdr_gamma={sdr_gamma:.4})"
        ));
    } else if frames.is_multiple_of(300) {
        let fps = start_lock
            .lock()
            .ok()
            .map(|mut t| {
                let now = std::time::Instant::now();
                let secs = now.duration_since(*t).as_secs_f64();
                *t = now;
                if secs > 0.001 {
                    300.0 / secs
                } else {
                    0.0
                }
            })
            .unwrap_or(0.0);
        log_line(&format!(
            "flat3d-aw2-proxy: W4 two-view renderWorld frame={frames} ({fps:.1} real fps)"
        ));
    }
    right_ret
}

/// W5 (`#301`) Full-SBS HUD, menu, and Bink video isolation/duplication detour on
/// `rend::RendererInterface::renderHUD` (`0x223aa00`):
///
/// 1. Temporarily narrows `sc_w` (`0x3ae4680`) from `3840 -> 1920` for the duration of `renderHUD`
///    so Coherent Gameface (`[this+0x5a8]->vtable[1](&0x3ae4680)`) and Northlight's 2D UI scissor
///    (`0x220b323`) size and lay out every HUD element, menu, and prompt inside `1920x1080`
///    instead of clipping off the right edge.
/// 2. On 3D gameplay frames (`LEFT_EYE_CAPTURED == true`), swaps `left_eye_tex` into
///    `m_pCreatedColorTarget`, runs `orig(this)` for `Eye::Left`, restores `Eye::Right`, and runs
///    `orig(this)` for `Eye::Right` so both eyes receive pixel-identical `0 px` disparity HUD.
/// 3. On menu / loading / Bink FMV frames (`LEFT_EYE_CAPTURED == false`), ensures `out = 1920x1080`
///    and `vp = (1920, 0)`, runs `orig(this)` once, and captures `m_pCreatedColorTarget` into
///    `left_eye_tex` so both eyes display the identical flat `16:9` menu/FMV at `0 px` disparity.
unsafe extern "C" fn detour_render_hud(this: *mut c_void) {
    let orig_addr = ORIG_RENDER_HUD.load(Ordering::Acquire);
    let orig: RenderHudFn = std::mem::transmute(orig_addr);

    let two_view = STEREO_STATE
        .get()
        .and_then(|lock| lock.lock().ok())
        .is_some_and(|sm| sm.config().enabled && sm.mode() == ShiftMode::TwoView);

    let base = MODULE_BASE.load(Ordering::Acquire) as *mut u8;
    if !two_view || base.is_null() || this.is_null() {
        orig(this);
        return;
    }

    let sc_w_ptr = base.add(0x3ae4680).cast::<u32>();
    let sc_w = *sc_w_ptr;
    let sc_h = *(base.add(0x3ae4684).cast::<u32>());
    if sc_w < 3840 || sc_h < 1080 {
        orig(this);
        return;
    }

    let eye_w = sc_w / 2;
    let eye_h = sc_h;
    *(base.add(0x3ae46b8).cast::<u32>()) = eye_w;
    *(base.add(0x3ae46bc).cast::<u32>()) = eye_h;
    *(base.add(0x3ae4688).cast::<u32>()) = eye_w;
    *(base.add(0x3ae468c).cast::<u32>()) = 0;

    // Report `1920x1080` display width to Coherent Gameface (`0x223b7a0`) and 2D UI scissor
    // (`0x220b323`) while `renderHUD` executes, then restore `3840` immediately on return.
    *sc_w_ptr = eye_w;

    if LEFT_EYE_CAPTURED.load(Ordering::Acquire) {
        let created_rt = *(this.cast::<u8>().add(0x448).cast::<*const *const u8>());
        let mut swapped = false;
        if !created_rt.is_null() {
            let tex = *created_rt;
            let (res, st) = read_tex_res_and_state(tex);
            swapped = with_active_cmd_list(base, |cmd_list| {
                sbs_d3d12::swap_in_left_eye_for_hud(cmd_list, res, st)
            })
            .unwrap_or(false);
        }
        if swapped {
            // Draw 1920x1080 HUD onto Eye::Left inside `m_pCreatedColorTarget`.
            orig(this);

            let created_rt_after = *(this.cast::<u8>().add(0x448).cast::<*const *const u8>());
            if !created_rt_after.is_null() {
                let tex = *created_rt_after;
                let (res, st) = read_tex_res_and_state(tex);
                let _ = with_active_cmd_list(base, |cmd_list| {
                    sbs_d3d12::restore_right_eye_after_left_hud(cmd_list, res, st)
                });
            }
            // Draw identical 1920x1080 HUD onto Eye::Right inside `m_pCreatedColorTarget`.
            orig(this);

            if !LOGGED_HUD_DUPLICATION.swap(true, Ordering::AcqRel) {
                log_line(&format!(
                    "flat3d-aw2-proxy: W5 HUD duplicated to both {eye_w}x{eye_h} eyes (sc_w clamped {sc_w}->{eye_w} during renderHUD)"
                ));
            }
        } else {
            orig(this);
        }
    } else {
        // Menu / loading / Bink FMV frame (`renderWorld` did not run): render once at 1920x1080
        // and mirror `m_pCreatedColorTarget` to Left eye for 0 px screen-plane parity.
        orig(this);
        let created_rt = *(this.cast::<u8>().add(0x448).cast::<*const *const u8>());
        if !created_rt.is_null() {
            let tex = *created_rt;
            let (res, st) = read_tex_res_and_state(tex);
            let ok = with_active_cmd_list(base, |cmd_list| {
                sbs_d3d12::capture_left_eye(cmd_list, res, st)
            })
            .unwrap_or(false);
            LEFT_EYE_CAPTURED.store(ok, Ordering::Release);
        }
    }

    *sc_w_ptr = sc_w;
}

/// Clamps super-ultrawide (`32:9`, e.g. `3840x1080`) Coherent Gameface view creation widths to
/// single-eye `16:9` (`1920x1080`) in `TwoView` mode (`W5`, `#301`).
unsafe extern "C" fn detour_coherent_create_view(
    this: *mut c_void,
    desc: *mut c_void,
    flags: u32,
    mut width: i32,
    mut height: i32,
    extra: *mut c_void,
) -> i32 {
    let orig: CoherentCreateViewFn =
        std::mem::transmute(ORIG_COHERENT_CREATE_VIEW.load(Ordering::Acquire));
    let eye_dims = STEREO_STATE
        .get()
        .and_then(|lock| lock.lock().ok())
        .and_then(|sm| {
            if sm.config().enabled && sm.mode() == ShiftMode::TwoView {
                Some((
                    sm.config().eye_width() as i32,
                    sm.config().sbs_height as i32,
                ))
            } else {
                None
            }
        });
    let orig_w = width;
    let orig_h = height;
    let mut clamped = false;
    let mut sys_w_before = 0i32;
    let mut sys_w_after = 0i32;
    if let Some((eye_w, eye_h)) = eye_dims {
        if !this.is_null() {
            let sys_w_ptr = this.cast::<u8>().add(0x30).cast::<i32>();
            let sys_h_ptr = this.cast::<u8>().add(0x34).cast::<i32>();
            let sw = *sys_w_ptr;
            let sh = *sys_h_ptr;
            sys_w_before = sw;
            if sw >= 2560 && sh > 0 && (f64::from(sw) / f64::from(sh)) > 2.4 {
                *sys_w_ptr = sw / 2;
                clamped = true;
            }
            sys_w_after = *sys_w_ptr;
        }
        if width >= 2560 && height > 0 && (f64::from(width) / f64::from(height)) > 2.4 {
            width /= 2;
            clamped = true;
        } else if width <= 0 && flags != 0 {
            width = eye_w;
            if height <= 0 {
                height = eye_h;
            }
        }
    }
    if clamped && !LOGGED_COHERENT_CLAMP.swap(true, Ordering::AcqRel) {
        log_line(&format!(
            "flat3d-aw2-proxy: W5 Coherent createView clamped 32:9 -> 16:9 per eye (sys_w={sys_w_before}->{sys_w_after}, req={orig_w}x{orig_h}->{width}x{height})"
        ));
    }
    orig(this, desc, flags, width, height, extra)
}

/// Clamps super-ultrawide (`32:9`, e.g. `3840x1080`) Coherent Gameface `View::Resize` widths to
/// single-eye `16:9` (`1920x1080`) across all 4 resize call sites (`W5`, `#301`).
unsafe extern "C" fn detour_coherent_resize_view(
    this: *mut c_void,
    view: *mut c_void,
    mut width: i32,
    height: i32,
    flags: u32,
) {
    let orig: CoherentResizeViewFn =
        std::mem::transmute(ORIG_COHERENT_RESIZE_VIEW.load(Ordering::Acquire));
    let two_view = STEREO_STATE
        .get()
        .and_then(|lock| lock.lock().ok())
        .is_some_and(|sm| sm.config().enabled && sm.mode() == ShiftMode::TwoView);
    if two_view {
        if !this.is_null() {
            let sys_w_ptr = this.cast::<u8>().add(0x30).cast::<i32>();
            let sys_h_ptr = this.cast::<u8>().add(0x34).cast::<i32>();
            let sw = *sys_w_ptr;
            let sh = *sys_h_ptr;
            if sw >= 2560 && sh > 0 && (f64::from(sw) / f64::from(sh)) > 2.4 {
                *sys_w_ptr = sw / 2;
            }
        }
        if width >= 2560 && height > 0 && (f64::from(width) / f64::from(height)) > 2.4 {
            width /= 2;
        }
    }
    orig(this, view, width, height, flags);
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

// Minimal raw DXGI COM ABI definitions for `[[rcx]+8]` swapchain inspection with zero external
// crate dependencies.

#[repr(C)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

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

#[derive(Default)]
struct SwapchainTracker {
    last_swapchain: usize,
    last_width: u32,
    last_height: u32,
    last_format: u32,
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

unsafe fn record_present_swapchain(swapchain: *mut c_void, desc: &DxgiSwapChainDesc) {
    let Some(lock) = SWAPCHAIN_TRACKER.get() else {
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
        log_line(&format!(
            "flat3d-aw2-proxy: swapchain 0x{sc_addr:x} active {}x{} fmt={} buffers={}",
            desc.buffer_desc.width,
            desc.buffer_desc.height,
            desc.buffer_desc.format,
            desc.buffer_count
        ));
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

    if let Some(lock) = STEREO_STATE.get() {
        if let Ok(mut sm) = lock.lock() {
            let _ = sm.on_present();
        }
    }
    if let Some((swapchain, ref desc)) = sc_info {
        record_present_swapchain(swapchain, desc);
    }
    if TWO_VIEW_FRAMES.load(Ordering::Acquire) >= 1
        && !LOGGED_PRESENT_PROBE.swap(true, Ordering::AcqRel)
    {
        log_present_probe(this);
    }

    if LEFT_EYE_CAPTURED.swap(false, Ordering::AcqRel) {
        let base = MODULE_BASE.load(Ordering::Acquire) as *const u8;
        if let Some((_, ref desc)) = sc_info {
            if !base.is_null() && !this.is_null() && desc.buffer_desc.width >= 3840 {
                let h = this.cast::<u8>();
                let idx = *(h.add(0x38).cast::<i32>());
                if (0..3).contains(&idx) {
                    let bb_tex = *(h.add(0x8 + (idx as usize) * 8).cast::<*const u8>());
                    let (bb_res, bb_st) = read_tex_res_and_state(bb_tex);
                    // `m_pCreatedColorTarget` (`R11G11B10_FLOAT`) holds linear HDR/tonemapped RGB;
                    // `inv_gamma < 0.0` selects exact sRGB OETF in `sbs_d3d12.rs` (`12.92*c` toe +
                    // `1.055*c^(1/2.4)-0.055`), matching `endOfFrame`'s `B8G8R8A8_UNORM_SRGB` copy.
                    let inv_gamma = -1.0f32;
                    let _ = with_active_cmd_list(base, |cmd_list| {
                        sbs_d3d12::composite_left_eye(
                            cmd_list,
                            bb_res,
                            bb_st,
                            desc.buffer_desc.width,
                            desc.buffer_desc.height,
                            desc.buffer_desc.format,
                            inv_gamma,
                        )
                    });
                }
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

fn is_alan_wake_2_exe() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let Some(name) = exe.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    name.eq_ignore_ascii_case("alanwake2.exe")
}

unsafe extern "system" fn deferred_init_thread(_param: *mut c_void) -> u32 {
    ensure_hooks_initialized();
    0
}

/// Win32 DLL entry point invoked by the Windows / Wine PE loader.
#[no_mangle]
pub extern "system" fn DllMain(_module: *mut c_void, reason: u32, _reserved: *mut c_void) -> i32 {
    if reason == DLL_PROCESS_ATTACH {
        log_load();
        if is_alan_wake_2_exe() {
            // Spawn a background thread so hooks arm even if AlanWake2.exe never calls
            // a forwarded version.dll export during startup.
            let handle = unsafe {
                CreateThread(
                    ptr::null(),
                    0,
                    Some(deferred_init_thread),
                    ptr::null_mut(),
                    0,
                    ptr::null_mut(),
                )
            };
            if !handle.is_null() {
                unsafe {
                    CloseHandle(handle);
                }
            }
        }
    }
    1
}
