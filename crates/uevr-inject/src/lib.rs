//! Windows process-discovery and remote-thread DLL injector for UEVR under Proton.
//!
//! # Architectural Role
//!
//! When Flat to 3D launches an Unreal Engine 4/5 title through the UEVR route
//! (`crates/engine/src/injectors/uevr.rs`, SPEC M14), the Linux wrapper cannot inject a
//! Windows `.dll` into a Wine/Proton process from outside the Wine server session. Instead,
//! `flat3d-uevr-inject` is cross-compiled on Linux to a standalone x86_64 Windows PE binary
//! (`flat3d-uevr-inject.exe`, built via `clang-cl` + `xwin` in `tools/build-win.sh`) and
//! handed to Proton via `PROTON_REMOTE_DEBUG_CMD`. Proton starts this `.exe` inside the
//! same Wine prefix and `wineserver` session as the game so Win32 ToolHelp snapshots and
//! `CreateRemoteThread` calls can see and modify the game process directly.
//!
//! # Crate Layout & Host Testability
//!
//! - [`args`]: Pure command-line grammar, Windows path validation, exit-code constants, and
//!   structured single-line error formatting. Compiled on both Linux and Windows so Linux CI
//!   can verify the CLI contract against golden `PROTON_REMOTE_DEBUG_CMD` fixtures.
//! - [`pick`]: Pure process-selection heuristics and loaded-module deduplication. Handles
//!   Unreal Engine's two-process launch pattern (root bootstrapper `.exe` vs real shipping
//!   executable under `\Binaries\Win64\`) via [`pick::Waiter`] so Linux unit tests can exercise
//!   every race and timeout transition deterministically without a Windows host.
//! - `win` (`#[cfg(windows)]` only): Win32 FFI execution engine using `windows-sys` —
//!   ToolHelp32 process/module enumeration, RAII kernel handle/remote-VM guards, and
//!   `LoadLibraryW` remote-thread injection.

pub mod args;
pub mod pick;
#[cfg(windows)]
pub mod win;
