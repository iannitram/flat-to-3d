//! Windows x64 `version.dll` 17-export forwarder, `InitOnceExecuteOnce` post-loader detour
//! installer, `VK_F8` / `VK_F9` hotkey poller, and swapchain tracker for `AlanWake2.exe` (`#293`,
//! `#299`, `#300`, `#301`).
//!
//! There is no stereo output path here: the alternate-eye frame-pair retainer was removed because
//! alternate-eye rendering is never used (ruling 78). The two-real-views route is still open.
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
use std::sync::{Mutex, Once, OnceLock};

use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows_sys::Win32::System::Threading::GetCurrentProcessId;

use crate::config::{ShiftMode, StereoConfig, CONFIG_FILENAME};
use crate::patterns::{
    self, HookSpec, DEVICE_PRESENT_FN, RENDER_WORLD, RENDER_WORLD_INTERNAL,
    REND_VIEW_SET_VIEW_TO_WORLD, REND_VIEW_SET_WORLD_TO_VIEW, SET_VIEW_TO_CLIP,
    SWAPCHAIN_CREATE_FN, X64_ABS_JMP_LEN,
};
use crate::view_stereo::{
    enter_render_world_internal, Eye, StereoStateMachine, MIN_VIEW_SPAN_BYTES,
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

static ORIG_DEVICE_IO_CONTROL: AtomicUsize = AtomicUsize::new(0);
static LOGGED_SSD_SPOOF: AtomicBool = AtomicBool::new(false);
static ORIG_RENDER_WORLD: AtomicUsize = AtomicUsize::new(0);
static ORIG_RENDER_WORLD_INTERNAL: AtomicUsize = AtomicUsize::new(0);
static TWO_VIEW_FRAMES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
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
    // SAFETY: all 6 hook targets passed SHA-256 and exact prologue signature verification above,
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
            "flat3d-aw2-proxy: verified Epic {} SHA-256 {}; installed Northlight hooks (rw=0x{:x}, rwi=0x{:x}, w2v=0x{:x}, v2w=0x{:x}, v2c=0x{:x}, present=0x{:x}, swapchain=0x{:x}) mode={} ipd_mm={:.1} conv_m={:.2}",
            patterns::EXPECTED_EPIC_BUILD,
            patterns::EXPECTED_EXE_SHA256,
            verified.render_world,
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
        if property_id == STORAGE_DEVICE_SEEK_PENALTY_PROPERTY {
            #[repr(C)]
            struct DeviceSeekPenaltyDescriptor {
                version: u32,
                size: u32,
                incurs_seek_penalty: u8,
                _pad: [u8; 3],
            }
            let desc = DeviceSeekPenaltyDescriptor {
                version: 12,
                size: 12,
                incurs_seek_penalty: 0,
                _pad: [0; 3],
            };
            ptr::write_unaligned(out_buffer.cast::<DeviceSeekPenaltyDescriptor>(), desc);
            if !bytes_returned.is_null() {
                ptr::write_unaligned(bytes_returned, 12);
            }
            if !LOGGED_SSD_SPOOF.swap(true, Ordering::AcqRel) {
                log_line(
                    "flat3d-aw2-proxy: reported IncursSeekPenalty=false (SSD/NVMe) for StorageDeviceSeekPenaltyProperty",
                );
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

unsafe extern "C" fn detour_render_world(
    this: *mut c_void,
    frame_params: *mut c_void,
    dir_light: *mut c_void,
    frame_capture: *const c_void,
) -> u64 {
    let orig_addr = ORIG_RENDER_WORLD.load(Ordering::Acquire);
    let orig: RenderWorldFn = std::mem::transmute(orig_addr);

    let two_view = STEREO_STATE
        .get()
        .and_then(|lock| lock.lock().ok())
        .is_some_and(|sm| sm.config().enabled && sm.mode() == ShiftMode::TwoView);

    if !two_view {
        return orig(this, frame_params, dir_light, frame_capture);
    }

    // W4 (#300, ruling 78): render both real views (Eye::Left then Eye::Right) in the same frame.
    if let Some(lock) = STEREO_STATE.get() {
        if let Ok(mut sm) = lock.lock() {
            sm.set_two_view_eye(Some(Eye::Left));
        }
    }
    let _left_ret = orig(this, frame_params, dir_light, frame_capture);

    if let Some(lock) = STEREO_STATE.get() {
        if let Ok(mut sm) = lock.lock() {
            sm.set_two_view_eye(Some(Eye::Right));
        }
    }
    let right_ret = orig(this, frame_params, dir_light, frame_capture);

    if let Some(lock) = STEREO_STATE.get() {
        if let Ok(mut sm) = lock.lock() {
            sm.set_two_view_eye(None);
        }
    }
    let frames = TWO_VIEW_FRAMES.fetch_add(1, Ordering::Relaxed) + 1;
    if frames == 1 || frames.is_multiple_of(300) {
        log_line(&format!(
            "flat3d-aw2-proxy: W4 two-view renderWorld frame={} (L+R rendered in same frame)",
            frames
        ));
    }
    right_ret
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
