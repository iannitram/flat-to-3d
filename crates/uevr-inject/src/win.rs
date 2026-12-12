//! Win32 ToolHelp32 enumeration and `CreateRemoteThread` + `LoadLibraryW` DLL injection.
//!
//! # Why This Module Is `#[cfg(windows)]` Only
//!
//! Compiled exclusively for `x86_64-pc-windows-msvc` and executed under Proton inside the
//! game's Wine prefix (`PROTON_REMOTE_DEBUG_CMD`). Within a shared `wineserver` session, Wine
//! implements Win32 process snapshots (`CreateToolhelp32Snapshot`), cross-process virtual memory
//! (`VirtualAllocEx` / `WriteProcessMemory`), and remote thread creation (`CreateRemoteThread`)
//! across Wine processes just as native Windows NT does.
//!
//! # Key Win32 / Wine Design Invariants
//!
//! 1. **64-bit `HMODULE` truncation hazard**: `CreateRemoteThread` passes a `LPTHREAD_START_ROUTINE`
//!    whose return type is `DWORD` (`u32`), whereas `LoadLibraryW` on x86_64 returns a 64-bit
//!    `HMODULE` (`isize`). Because `GetExitCodeThread` would truncate a valid 64-bit base address
//!    whose low 32 bits happen to be `0`, [`run`] verifies success by re-snapshotting
//!    [`module_list`] after `WaitForSingleObject` and checking [`pick::has_module`].
//! 2. **Target-process UAF safety on timeout**: If `WaitForSingleObject` times out (60s) or fails,
//!    the remote thread inside the game may still wake up and dereference its UTF-16 path pointer.
//!    [`inject_one`] intentionally `std::mem::forget`s [`RemoteMemory`] on non-`WAIT_OBJECT_0`
//!    outcomes so `VirtualFreeEx` never unmaps memory under a live remote thread.
//! 3. **Transient `ERROR_BAD_LENGTH` (`24`) on module snapshots**: When a process is actively
//!    loading DLLs, `CreateToolhelp32Snapshot(TH32CS_SNAPMODULE, pid)` can return Win32 error `24`
//!    (`ERROR_BAD_LENGTH`). [`module_list`] retries up to 5 times with a 100 ms backoff.

use std::ffi::{c_void, OsStr};
use std::mem::{size_of, transmute};
use std::os::windows::ffi::OsStrExt;
use std::thread::sleep;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_GEN_FAILURE, ERROR_TIMEOUT, HANDLE, INVALID_HANDLE_VALUE,
    WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::System::Diagnostics::Debug::WriteProcessMemory;
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Module32FirstW, Module32NextW, Process32FirstW, Process32NextW,
    MODULEENTRY32W, PROCESSENTRY32W, TH32CS_SNAPMODULE, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::Memory::{
    VirtualAllocEx, VirtualFreeEx, MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE,
};
use windows_sys::Win32::System::Threading::{
    CreateRemoteThread, OpenProcess, QueryFullProcessImageNameW, WaitForSingleObject,
    PROCESS_CREATE_THREAD, PROCESS_NAME_WIN32, PROCESS_QUERY_INFORMATION,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_OPERATION, PROCESS_VM_READ, PROCESS_VM_WRITE,
};

use crate::args::{self, Args, Target};
use crate::pick::{self, Waiter};

/// Actionable remediation hint attached to all `error[inject]` diagnostics.
const INJECT_FIX: &str = "check that the dll exists; flat3d-inject setup fetch uevr fetches UEVR";

/// Win32 error `ERROR_BAD_LENGTH` (`24`), returned transiently by `CreateToolhelp32Snapshot`
/// when the target process's PEB module list grows between internal buffer sizing and copy.
const ERROR_BAD_LENGTH: u32 = 24;

/// RAII guard for an owned Win32 kernel `HANDLE` (`OpenProcess`, `CreateToolhelp32Snapshot`,
/// `CreateRemoteThread`).
///
/// Normalizes both Win32 failure sentinels (`NULL` from `OpenProcess`/`CreateRemoteThread` and
/// `INVALID_HANDLE_VALUE` from `CreateToolhelp32Snapshot`) into `None` at construction, and
/// closes the handle automatically on scope exit.
struct Handle(HANDLE);

impl Handle {
    /// Wraps `handle` if it is neither null nor `INVALID_HANDLE_VALUE`; returns `None` otherwise.
    fn new(handle: HANDLE) -> Option<Self> {
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            None
        } else {
            Some(Self(handle))
        }
    }

    /// Returns the underlying raw Win32 `HANDLE` without transferring ownership.
    fn get(&self) -> HANDLE {
        self.0
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
            // SAFETY: this wrapper owns a valid Win32 handle.
            unsafe { CloseHandle(self.0) };
        }
    }
}

/// Encodes a Rust UTF-8 `&str` into a NUL-terminated UTF-16 (`WCHAR`) buffer for `*W` Win32 APIs.
fn wide_string(value: &str) -> Vec<u16> {
    OsStr::new(value).encode_wide().chain(Some(0)).collect()
}

/// Decodes a fixed-size Win32 UTF-16 array (such as `szExeFile` or `szModule`) up to its first
/// NUL code unit, replacing any unpaired surrogates lossily rather than panicking.
fn nul_terminated_string(value: &[u16]) -> String {
    let end = value
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(value.len());
    String::from_utf16_lossy(&value[..end])
}

/// Enumerates every visible process in the current Wine/Windows session as `(pid, image_path)`.
///
/// Prefers the full Win32 path from [`process_path`] (`QueryFullProcessImageNameW`) so
/// [`crate::pick::choose`] can inspect `\Binaries\Win64\`, falling back to `PROCESSENTRY32W`'s
/// basename-only `szExeFile` when `OpenProcess` lacks permission on system/protected PIDs.
/// Returns `Err(GetLastError())` only if `CreateToolhelp32Snapshot` itself fails.
fn process_list() -> Result<Vec<(u32, String)>, u32> {
    // SAFETY: the snapshot API accepts these fixed flags and process id.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    let snapshot = Handle::new(snapshot).ok_or_else(|| unsafe { GetLastError() })?;
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        cntUsage: 0,
        th32ProcessID: 0,
        th32DefaultHeapID: 0,
        th32ModuleID: 0,
        cntThreads: 0,
        th32ParentProcessID: 0,
        pcPriClassBase: 0,
        dwFlags: 0,
        szExeFile: [0; 260],
    };
    let mut found = Vec::new();
    // SAFETY: entry has its required size and the snapshot remains open here.
    let mut more = unsafe { Process32FirstW(snapshot.get(), &mut entry) } != 0;
    while more {
        let fallback = nul_terminated_string(&entry.szExeFile);
        let path = process_path(entry.th32ProcessID).unwrap_or(fallback);
        found.push((entry.th32ProcessID, path));
        // SAFETY: entry and snapshot are valid for this enumeration.
        more = unsafe { Process32NextW(snapshot.get(), &mut entry) } != 0;
    }
    Ok(found)
}

/// Queries the full Win32 filesystem path (up to 32,768 UTF-16 code units for long paths) of
/// `pid` using minimal `PROCESS_QUERY_LIMITED_INFORMATION` access rights.
///
/// Returns `None` if the process exited between snapshot and `OpenProcess` or denies access.
fn process_path(pid: u32) -> Option<String> {
    // SAFETY: requests query-only access to the specified process.
    let process = Handle::new(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) })?;
    let mut buffer = vec![0u16; 32_768];
    let mut length = buffer.len() as u32;
    // SAFETY: buffer is writable and length describes its capacity.
    let ok = unsafe {
        QueryFullProcessImageNameW(
            process.get(),
            PROCESS_NAME_WIN32,
            buffer.as_mut_ptr(),
            &mut length,
        )
    };
    (ok != 0).then(|| String::from_utf16_lossy(&buffer[..length as usize]))
}

/// Lists loaded module basenames (`MODULEENTRY32W::szModule`) for `pid`.
///
/// Retries up to 5 times (100 ms apart) when `CreateToolhelp32Snapshot` returns Win32 error `24`
/// (`ERROR_BAD_LENGTH`), which occurs transiently while the target process's PEB loader list is
/// changing during startup or right after `LoadLibraryW`.
fn module_list(pid: u32) -> Result<Vec<String>, u32> {
    let mut last_error = 0;
    for attempt in 0..=5 {
        // SAFETY: the module snapshot is scoped to the selected process id.
        let raw = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPMODULE, pid) };
        let Some(snapshot) = Handle::new(raw) else {
            // SAFETY: GetLastError reports why the snapshot call failed.
            last_error = unsafe { GetLastError() };
            if last_error == ERROR_BAD_LENGTH && attempt < 5 {
                sleep(Duration::from_millis(100));
                continue;
            }
            return Err(last_error);
        };
        let mut entry = MODULEENTRY32W {
            dwSize: size_of::<MODULEENTRY32W>() as u32,
            th32ModuleID: 0,
            th32ProcessID: 0,
            GlblcntUsage: 0,
            ProccntUsage: 0,
            modBaseAddr: std::ptr::null_mut(),
            modBaseSize: 0,
            hModule: std::ptr::null_mut(),
            szModule: [0; 256],
            szExePath: [0; 260],
        };
        // SAFETY: entry has its required size and the snapshot remains open here.
        let mut more = unsafe { Module32FirstW(snapshot.get(), &mut entry) } != 0;
        let mut modules = Vec::new();
        while more {
            modules.push(nul_terminated_string(&entry.szModule));
            // SAFETY: entry and snapshot are valid for this enumeration.
            more = unsafe { Module32NextW(snapshot.get(), &mut entry) } != 0;
        }
        return Ok(modules);
    }
    Err(last_error)
}

/// Injects a single DLL (given as an absolute Windows path) into `pid` by allocating the UTF-16
/// path inside `pid`'s virtual address space and running `kernel32!LoadLibraryW` on a remote
/// thread.
///
/// # Invariants & Subtle Details
///
/// - `kernel32.dll` is mapped at the same base address across 64-bit processes in the same
///   Windows/Wine session, so `GetProcAddress(GetModuleHandleW("kernel32.dll"), "LoadLibraryW")`
///   in the injector yields the valid entry point inside `pid`.
/// - Waits up to `60_000 ms` (60 seconds) for `DllMain(DLL_PROCESS_ATTACH)` to return.
/// - Does *not* inspect the thread's 32-bit exit code (which truncates 64-bit `HMODULE`s); the
///   caller confirms load success via [`module_list`] + [`pick::has_module`].
fn inject_one(pid: u32, dll: &str) -> Result<(), u32> {
    let path = wide_string(dll);
    // SAFETY: the requested rights are needed for remote LoadLibraryW injection.
    let process = Handle::new(unsafe {
        OpenProcess(
            PROCESS_CREATE_THREAD
                | PROCESS_QUERY_INFORMATION
                | PROCESS_VM_OPERATION
                | PROCESS_VM_WRITE
                | PROCESS_VM_READ,
            0,
            pid,
        )
    })
    .ok_or_else(|| unsafe { GetLastError() })?;
    // SAFETY: allocates writable storage in the target process for the UTF-16 path.
    let remote_path = unsafe {
        VirtualAllocEx(
            process.get(),
            std::ptr::null(),
            path.len() * size_of::<u16>(),
            MEM_COMMIT | MEM_RESERVE,
            PAGE_READWRITE,
        )
    };
    if remote_path.is_null() {
        return Err(unsafe { GetLastError() });
    }
    let remote_memory = RemoteMemory {
        process: process.get(),
        address: remote_path,
    };
    let mut written = 0usize;
    // SAFETY: local path is readable and remote allocation is large enough.
    let wrote = unsafe {
        WriteProcessMemory(
            process.get(),
            remote_path,
            path.as_ptr().cast(),
            path.len() * size_of::<u16>(),
            &mut written,
        )
    };
    if wrote == 0 || written != path.len() * size_of::<u16>() {
        return Err(unsafe { GetLastError() });
    }

    // SAFETY: kernel32.dll is loaded in this process and the name is NUL-terminated.
    let kernel = unsafe { GetModuleHandleW(windows_sys::w!("kernel32.dll")) };
    if kernel.is_null() {
        return Err(unsafe { GetLastError() });
    }
    // SAFETY: the function name is NUL-terminated and its symbol is requested from kernel32.
    let Some(load_library) = (unsafe { GetProcAddress(kernel, c"LoadLibraryW".as_ptr().cast()) })
    else {
        return Err(unsafe { GetLastError() });
    };
    // SAFETY: LoadLibraryW is an extern-system function taking one UTF-16 path pointer.
    let start: unsafe extern "system" fn(*mut c_void) -> u32 = unsafe {
        transmute::<
            unsafe extern "system" fn() -> isize,
            unsafe extern "system" fn(*mut c_void) -> u32,
        >(load_library)
    };
    // SAFETY: the function and parameter use the Win32 remote-thread ABI.
    let thread = Handle::new(unsafe {
        CreateRemoteThread(
            process.get(),
            std::ptr::null(),
            0,
            Some(start),
            remote_path.cast_const(),
            0,
            std::ptr::null_mut(),
        )
    })
    .ok_or_else(|| unsafe { GetLastError() })?;
    // SAFETY: thread is a valid handle owned by this scope.
    let wait = unsafe { WaitForSingleObject(thread.get(), 60_000) };
    if wait != WAIT_OBJECT_0 {
        let error = match wait {
            WAIT_TIMEOUT => ERROR_TIMEOUT,
            WAIT_FAILED => unsafe { GetLastError() },
            _ => ERROR_GEN_FAILURE,
        };
        // The remote thread may still read its path. Let the target process
        // reclaim the allocation when it exits.
        std::mem::forget(remote_memory);
        return Err(error);
    }
    drop(remote_memory);
    Ok(())
}

/// RAII guard that releases a `VirtualAllocEx` buffer in the target process once `LoadLibraryW`
/// has finished reading the DLL path (or if `WriteProcessMemory` / `CreateRemoteThread` fails
/// before a remote thread starts).
///
/// Note: `process` must outlive `RemoteMemory` (ensured in [`inject_one`] by declaring `process`
/// before `remote_memory`, so Rust drops `remote_memory` before closing `process`).
struct RemoteMemory {
    process: HANDLE,
    address: *mut c_void,
}

impl Drop for RemoteMemory {
    fn drop(&mut self) {
        // SAFETY: address is an allocation from VirtualAllocEx in process.
        unsafe { VirtualFreeEx(self.process, self.address, 0, MEM_RELEASE) };
    }
}

/// Prints a formatted `flat3d-uevr-inject: error[...]` line to `stderr` and wraps `code` in
/// [`std::process::ExitCode`].
fn fail(token: &str, msg: &str, fix: &str, code: u8) -> std::process::ExitCode {
    eprintln!("{}", args::error_line(token, msg, fix));
    std::process::ExitCode::from(code)
}

/// Executes the end-to-end Windows injection sequence for validated `args`:
///
/// 1. **Target resolution**: Uses `pid` directly (`Target::Pid`) or polls [`process_list`] every
///    500 ms through [`Waiter::step`] up to `args.wait_s` (`Target::Exe`), failing with
///    [`args::EXIT_NO_GAME`] (`4`) on timeout.
/// 2. **Engine settle delay**: Sleeps `args.delay_s` seconds so Unreal finishes creating its
///    graphics device/swapchain before UEVR hooks render queues.
/// 3. **Ordered idempotent DLL injection**: Snapshots loaded modules, skips any `--dll` whose
///    basename is already present, injects each remaining DLL via [`inject_one`], and re-checks
///    [`module_list`] after each `CreateRemoteThread` completion (reporting `GetLastError=0` with
///    [`args::EXIT_INJECT`] if `LoadLibraryW` failed inside the remote process).
pub fn run(args: &Args) -> std::process::ExitCode {
    let pid = match &args.target {
        Target::Pid(pid) => *pid,
        Target::Exe(stem) => {
            let started = Instant::now();
            let mut waiter = Waiter::new(stem);
            loop {
                let processes = match process_list() {
                    Ok(processes) => processes,
                    Err(error) => {
                        return fail(
                            "inject",
                            &format!("process snapshot GetLastError={error}"),
                            INJECT_FIX,
                            args::EXIT_INJECT,
                        );
                    }
                };
                if let Some(pid) = waiter.step(&processes, started.elapsed().as_millis() as u64) {
                    break pid;
                }
                if started.elapsed() >= Duration::from_secs(args.wait_s) {
                    return fail(
                        "no-game",
                        &format!("no {stem}.exe after {}s", args.wait_s),
                        "start the game from Steam, or raise --wait",
                        args::EXIT_NO_GAME,
                    );
                }
                sleep(Duration::from_millis(500));
            }
        }
    };

    sleep(Duration::from_secs(args.delay_s));
    let mut modules = match module_list(pid) {
        Ok(modules) => modules,
        Err(error) => {
            return fail(
                "inject",
                &format!("module snapshot GetLastError={error}"),
                INJECT_FIX,
                args::EXIT_INJECT,
            );
        }
    };
    for dll in &args.dlls {
        if pick::has_module(&modules, dll) {
            continue;
        }
        if let Err(error) = inject_one(pid, dll) {
            return fail(
                "inject",
                &format!("{dll}: GetLastError={error}"),
                INJECT_FIX,
                args::EXIT_INJECT,
            );
        }
        modules = match module_list(pid) {
            Ok(modules) => modules,
            Err(error) => {
                return fail(
                    "inject",
                    &format!("module snapshot GetLastError={error}"),
                    INJECT_FIX,
                    args::EXIT_INJECT,
                );
            }
        };
        if !pick::has_module(&modules, dll) {
            return fail(
                "inject",
                &format!("{dll}: GetLastError=0"),
                INJECT_FIX,
                args::EXIT_INJECT,
            );
        }
    }
    std::process::ExitCode::SUCCESS
}
