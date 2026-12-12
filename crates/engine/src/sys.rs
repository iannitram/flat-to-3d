//! Minimal OS primitives (effective Unix UID and wall-clock epoch seconds) without heavy `libc`
//! crate dependencies.
//!
//! # Architectural Role
//! Used by [`crate::cli`] and `flat3d-run` when constructing [`crate::paths::EnginePaths`] (to
//! derive the `/tmp/flat3d-<uid>` fallback runtime directory) and when stamping log entries or
//! audit records. Keeping these two helpers isolated here lets test suites inject fixed UIDs and
//! timestamps directly into lower-level functions instead of reading host OS globals.

/// Returns the calling process's effective Unix user ID (`geteuid`), or `0` on non-Unix targets.
///
/// Declares POSIX `geteuid()` directly via `extern "C"` (linked from the standard C library
/// already pulled in by `std`) so `flat3d-inject` avoids compiling a separate FFI wrapper crate
/// just for one infallibly thread-safe syscall.
pub fn current_uid() -> u32 {
    #[cfg(unix)]
    {
        unsafe extern "C" {
            fn geteuid() -> u32;
        }
        // SAFETY: geteuid has no preconditions and does not retain pointers.
        unsafe { geteuid() }
    }
    #[cfg(not(unix))]
    {
        0
    }
}

/// Returns the current wall-clock time as whole seconds since `1970-01-01T00:00:00Z`, or `0` if
/// the system real-time clock is set earlier than the Unix epoch (for example an uninitialized RTC
/// after battery drain).
pub fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or_default()
}
