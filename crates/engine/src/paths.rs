//! Centralized filesystem layout (`EnginePaths`) derived purely from an explicit environment map.
//!
//! # Architectural Role & Hermeticity
//! No engine module reads `std::env::var("HOME")` or hardcodes `/etc/os-release` or
//! `/sys/class/drm` directly during business logic. Instead, the CLI entry point (`cli.rs`), the
//! launch wrapper (`flat3d-run`), Desktop Mode (`crates/app`), and integration tests snapshot
//! environment variables into a `BTreeMap<String, String>` and construct [`EnginePaths::from_env`].
//! That single value threads every XDG, cache, log, binary, recipe, display-profile, DRM sysfs,
//! and hardware-profile path through the engine, making parallel integration tests completely
//! isolated inside temporary directories.
//!
//! # On-Disk Directory Map (Default XDG Layout)
//! - `config`: `~/.config/flat3d` (`settings` file for per-game 3D switches).
//! - `data`: `$XDG_DATA_HOME/flat3d` or `~/.local/share/flat3d` (`recipes/`, `displays/`,
//!   `systems/`, `pins`, `undo/`, `launch/`, `env/`, `installed.txt`).
//! - `cache_dir`: `$XDG_CACHE_HOME/flat3d` or `~/.cache/flat3d` (downloaded SHA-256-verified pins
//!   and unpacked `uevr/` payloads).
//! - `state_dir`: `$XDG_RUNTIME_DIR/flat3d` or `/tmp/flat3d-<uid>` (ephemeral `runs/run-<pid>.txt`
//!   files cleared on reboot/logout).
//! - `log_dir`: `~/.local/state/flat3d` (persistent `run.log` read by Desktop Mode and Decky).
//! - `bin`: `~/.local/bin` (`flat3d-inject` and `flat3d-run` user-space binaries).
//! - `recipe_dirs` / `display_dirs` / `system_dirs`:
//!   `$FLAT3D_SRC_DIR/{recipes,displays,systems}` (when non-empty) ahead of
//!   `<data>/{recipes,displays,systems}` so local checkouts or AppImage bundles can layer shipped
//!   data ahead of `~/.local/share/flat3d`.
//! - `drm_dir`: `$FLAT3D_DRM_DIR` (when non-empty) or `/sys/class/drm` for stateless DRM connector
//!   probing ([`crate::glasses`]).

use crate::api::ApiError;
use std::collections::BTreeMap;
use std::path::PathBuf;

/// Resolved filesystem roots and search paths for a single engine invocation or test fixture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnginePaths {
    /// User home directory resolved from `$HOME` (required; parent for Steam and default XDG dirs).
    pub home: PathBuf,
    /// Effective numeric Unix user ID (`geteuid`), used for `/tmp/flat3d-<uid>` runtime fallback.
    pub uid: u32,
    /// Ephemeral per-boot runtime directory (`$XDG_RUNTIME_DIR/flat3d` or `/tmp/flat3d-<uid>`).
    pub state_dir: PathBuf,
    /// Persistent user configuration directory (`~/.config/flat3d`).
    pub config: PathBuf,
    /// Persistent engine data directory (`$XDG_DATA_HOME/flat3d` or `~/.local/share/flat3d`).
    pub data: PathBuf,
    /// Download and extraction cache directory (`$XDG_CACHE_HOME/flat3d` or `~/.cache/flat3d`).
    pub cache_dir: PathBuf,
    /// Persistent diagnostic log directory (`~/.local/state/flat3d`).
    pub log_dir: PathBuf,
    /// User-space executable directory (`~/.local/bin`).
    pub bin: PathBuf,
    /// Ordered search path for `*.recipe` files (`$FLAT3D_SRC_DIR/recipes` if set, then
    /// `<data>/recipes`).
    pub recipe_dirs: Vec<PathBuf>,
    /// Ordered search path for `*.display` stereoscopic glasses profiles
    /// (`$FLAT3D_SRC_DIR/displays` if set, then `<data>/displays`).
    pub display_dirs: Vec<PathBuf>,
    /// Ordered search path for `*.system` hardware/OS profiles (`$FLAT3D_SRC_DIR/systems` if set,
    /// then `<data>/systems`).
    pub system_dirs: Vec<PathBuf>,
    /// Path to Linux DRM sysfs (`$FLAT3D_DRM_DIR` override for hermetic tests, else
    /// `/sys/class/drm`).
    pub drm_dir: PathBuf,
    /// Path to `os-release` (`$FLAT3D_OS_RELEASE` override for tests, else `/etc/os-release`).
    pub os_release: PathBuf,
}

impl EnginePaths {
    /// Derives all engine paths from an explicit `env` map and effective `uid` without touching
    /// global process state.
    ///
    /// # Edge Cases & Errors
    /// - Empty environment variable values (`""`) are treated identically to unset variables via
    ///   `.filter(|v| !v.is_empty())` so `XDG_DATA_HOME=""` falls back safely to `~/.local/share`
    ///   rather than resolving relative to the current working directory.
    /// - Returns [`ApiError`] with code `"not-found"` (`"HOME is not set"`) when `HOME` is missing
    ///   or empty, because Steam library discovery and user-space install targets cannot be
    ///   anchored safely without `$HOME`.
    pub fn from_env(env: &BTreeMap<String, String>, uid: u32) -> Result<EnginePaths, ApiError> {
        let home = env
            .get("HOME")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .ok_or_else(|| ApiError::new("not-found", "HOME is not set"))?;
        let config = home.join(".config/flat3d");
        let data = env
            .get("XDG_DATA_HOME")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".local/share"))
            .join("flat3d");
        let cache_dir = env
            .get("XDG_CACHE_HOME")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".cache"))
            .join("flat3d");
        let state = env.get("XDG_RUNTIME_DIR").map(String::as_str);
        let state_dir = PathBuf::from(crate::state::state_dir(state, uid));
        let log_dir = home.join(".local/state/flat3d");
        let bin = home.join(".local/bin");
        let mut recipe_dirs = Vec::new();
        let mut display_dirs = Vec::new();
        let mut system_dirs = Vec::new();
        if let Some(src) = env.get("FLAT3D_SRC_DIR").filter(|value| !value.is_empty()) {
            let src_path = PathBuf::from(src);
            recipe_dirs.push(src_path.join("recipes"));
            display_dirs.push(src_path.join("displays"));
            system_dirs.push(src_path.join("systems"));
        }
        recipe_dirs.push(data.join("recipes"));
        display_dirs.push(data.join("displays"));
        system_dirs.push(data.join("systems"));
        let drm_dir = env
            .get("FLAT3D_DRM_DIR")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(crate::glasses::DRM_DIR));
        let os_release = env
            .get("FLAT3D_OS_RELEASE")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(crate::systems::OS_RELEASE));
        Ok(Self {
            home,
            uid,
            state_dir,
            config,
            data,
            cache_dir,
            log_dir,
            bin,
            recipe_dirs,
            display_dirs,
            system_dirs,
            drm_dir,
            os_release,
        })
    }

    /// Path to the per-game 3D switch file (`~/.config/flat3d/settings`), read and written by
    /// [`crate::switches`].
    pub fn settings(&self) -> PathBuf {
        self.config.join("settings")
    }

    /// Path to the persistent launch wrapper log (`~/.local/state/flat3d/run.log`), appended by
    /// [`crate::wrapper`] and tailed by [`crate::face::logs::read_logs`].
    pub fn run_log(&self) -> PathBuf {
        self.log_dir.join("run.log")
    }

    /// Returns a clone of the root download/unpack cache directory (`~/.cache/flat3d`).
    pub fn cache(&self) -> PathBuf {
        self.cache_dir.clone()
    }

    /// Directory holding unpacked UEVR runtime artifacts (`~/.cache/flat3d/uevr`).
    pub fn uevr_cache(&self) -> PathBuf {
        self.cache().join("uevr")
    }

    /// Per-game environment override file (`<data>/env/<appid>.env`, e.g. `WINEDLLOVERRIDES`
    /// staged by stereo routes and merged by [`crate::wrapper`]).
    pub fn env_file(&self, appid: u32) -> PathBuf {
        self.data.join("env").join(format!("{appid}.env"))
    }

    /// Installed path of the Steam launch-option wrapper executable (`~/.local/bin/flat3d-run`).
    pub fn wrapper_bin(&self) -> PathBuf {
        self.bin.join("flat3d-run")
    }

    /// Installed copy of the SHA-256 download pin manifest (`<data>/pins`).
    pub fn pins(&self) -> PathBuf {
        self.data.join("pins")
    }
}
