# Epic SteamOS launcher: installed games, Proton prefix, and launch wrapper research (ER, #450)

Research baseline date: 2026-12-13. Issue #450 (`ER`, [SPEC](../../../SPEC.md) M9, M32, M40; rulings 55, 76, 77 in [DECISIONS.md](../DECISIONS.md)).

Heroic Games Launcher left 1.0 when Epic released its official SteamOS launcher (ruling 76, 2026-12-06); the earlier Heroic notes ([aw2-heroic-launch.md](../aw2-heroic-launch.md) and [epic-alan-wake-2-heroic-files.md](games/epic-alan-wake-2-heroic-files.md)) stay in the tree as historical context only, and `heroic.rs` / `heroic_wrapper.rs` were deleted in X1c (`#430`) after git tag `quest-wivrn-last`. Per ruling 76, the Epic side of the engine's store seam stays `NotBuilt` until the physical Strix Halo SteamOS machine session ([sessions/er-epic-launcher.toml](../../../sessions/er-epic-launcher.toml)) answers the five device questions in section 3.

Words used: **read in the code** means verified directly in this repository on 2026-12-13; **verified in WR (#289)** means proven statically on the installed `AlanWake2.exe` binary in [docs/hooks/epic-alan-wake-2.md](../../hooks/epic-alan-wake-2.md); **standard Epic layout** means the documented Windows / Wine Epic Games Launcher manifest layout to test against on SteamOS; and every live SteamOS launcher measurement not yet run on hardware is explicitly marked `pending owner run of sessions/er-epic-launcher.toml on Strix Halo` (rulings 52 and 76).

## 1. Engine architecture already built (`A4b`, #437)

Phase 1's store seam (`#437`, rulings 55, 76, 77) and route seam (`#434`, `#435`, rulings 74, 75) already isolate every Epic Games Store touchpoint so wiring `#450` after the device session requires zero changes to `catalog.rs`, `launch_decision.rs`, or either UI face:

1. **`Store` trait seam ([`crates/engine/src/store.rs`](../../../crates/engine/src/store.rs)):**
   - `InstalledGame { key: StoreKey, name: String, install_dir: PathBuf }` represents any installed title without synthetic `appid == 0` Steam records.
   - `Store` defines four methods: `id(&self) -> &'static str`, `installed_games(&self, paths: &EnginePaths) -> Result<Vec<InstalledGame>, ApiError>`, `add_wrapper(&self, paths: &EnginePaths, key: &StoreKey) -> Result<(), ApiError>`, and `remove_wrapper(&self, paths: &EnginePaths, key: &StoreKey) -> Result<(), ApiError>`.
   - `store::STORES` registers `&[&STEAM_STORE, &EPIC_STORE]`. While `EPIC_STORE` returns `NotBuilt` (`code: "not-built"`, tagged `(WP-31)`), `catalog::catalog` skips it cleanly and still lists all Steam games (`crates/engine/tests/store_seam.rs`).
2. **Store-keyed recipes ([`crates/engine/src/recipes.rs`](../../../crates/engine/src/recipes.rs) and [`recipes/epic-alan-wake-2.recipe`](../../../recipes/epic-alan-wake-2.recipe)):**
   - Non-Steam recipes use `<store>-<slug>.recipe` (`epic-alan-wake-2.recipe`) with an explicit `store-key: epic:AlanWake2` line and a plain `exe: AlanWake2.exe` line (normalized to `EPIC_EXE_KEY` so route-specific key checks ignore it).
   - `recipes/epic-alan-wake-2.recipe` ships at `stereo-status: build` with `route: aw2` so `load_recipes_keyed` and `doctor` validate the recipe continuously in CI while `flat3d-run` plays flat until `#450` and `W2`–`W7` pass on Strix Halo.
3. **Epic store & Proton `user_settings.py` module ([`crates/engine/src/epic_user_settings.rs`](../../../crates/engine/src/epic_user_settings.rs)):**
   - `EpicStore` (`EPIC_STORE`) currently returns `NotBuilt` for `installed_games`, `add_wrapper`, and `remove_wrapper` awaiting `#450`.
   - The same module already implements a complete, reference-counted Proton `user_settings.py` marker-block splicer (`# >>> flat-to-3d epic:<app_name> >>>` ... `# <<< flat-to-3d epic:<app_name> <<<`) targeting `$HOME/.config/epic-proton/user_settings.py`, backed by a shared pre-3D origin backup `<data>/undo/user_settings.py.flat3d-epic.bak` and per-title unified change journals (`<data>/undo/epic-<app_name>.txt`, `flat3d-journal 1`, ruling 75).
   - When Proton imports `user_settings.py` at container startup, the block checks whether `sys.argv` contains an argument whose basename matches `alanwake2.exe` (case-insensitive, `\` normalized to `/`) and populates Proton's `user_settings` dictionary with the 3D environment delta (`three_d_env`), appending `:`-delimited paths to `PRESSURE_VESSEL_FILESYSTEMS_RW` rather than clobbering existing entries.
4. **Northlight route stager ([`crates/engine/src/injectors/aw2.rs`](../../../crates/engine/src/injectors/aw2.rs)) and stereo proxy ([`games/alan-wake-2/proxy/`](../../../games/alan-wake-2/proxy/Cargo.toml)):**
   - `aw2::apply` patches `drive_c/users/steamuser/AppData/Local/Remedy/AlanWake2/renderer.ini` (UTF-8 JSON: disables VSync, motion blur, film grain, lens distortion, FSR frame generation, and DLSS frame generation), stages `<data>/bin/aw2/version.dll` (`tools/build-win.sh --aw2 --install`) into `<game_dir>/version.dll`, writes `<game_dir>/.flat3d-aw2`, and records every mutation in the atomic `Journal` for byte-exact `undo` (M40).
   - `Aw2Route::apply` on the Steam-only `ApplyContext` path remains `not-built` until `EpicStore` supplies the verified Epic install directory and Proton prefix from `#450`.

## 2. Static facts already verified from `WR` (#289) and standard Epic manifests

From the static binary analysis of the installed Alan Wake 2 copy on the Z13 ([docs/hooks/epic-alan-wake-2.md](../../hooks/epic-alan-wake-2.md)) and the initial game inspection ([epic-alan-wake-2.md](games/epic-alan-wake-2.md)):

- **Installed game binary (`verified in WR #289`):** `AlanWake2.exe` (`61,416,960` bytes, SHA-256 `09135f128c07cfa4598b22dd4754a98b2c1f4ff816bfcb1e336ecfb4462b4163`, PE file version `0.564.904.9`, product version `2026.2.3.0`, Epic store build `1.2.11`).
- **Per-install `.egstore` manifest (`verified in WR #289`):** Inside the game's installation folder sits `.egstore/E4DE7D7C40CD3B7BD5EA81E762A8E089.manifest`, which records Epic build `1.2.11` and lists `AlanWake2.exe`'s SHA-1 digest.
- **Standard Epic Games Launcher manifest layout under Windows / Proton (reference for device check 2):**
  - `drive_c/ProgramData/Epic/EpicGamesLauncher/Data/Manifests/*.item` — one UTF-8 JSON file per installed title containing `FormatVersion`, `bIsIncompleteInstall` (`false` when ready), `AppName` (e.g. `"AlanWake2"` or catalog item id), `DisplayName` (`"Alan Wake 2"`), `InstallLocation` (Windows path inside the prefix / Z: mapping), `LaunchExecutable` (`"AlanWake2.exe"`), `AppVersionString` (`"1.2.11"`), `CatalogNamespace`, and `CatalogItemId`.
  - `drive_c/ProgramData/Epic/UnrealEngineLauncher/LauncherInstalled.dat` — aggregate UTF-8 JSON object `{ "InstallationList": [ { "InstallLocation", "NamespaceId", "ItemId", "ArtifactId", "AppVersion", "AppName" } ] }`.
  - Note on `AppName` spelling: historical Heroic/Legendary metadata keyed Alan Wake 2 by catalog hex id `dc9d2e595d0e4650b35d659f90d41059`, whereas Epic's native `LauncherInstalled.dat` / `.item` manifests can expose either `AppName` / `ArtifactId` (`AlanWake2`) or that hex id. Device question 2 below pins down the exact `AppName` token written by Epic's official SteamOS launcher so `recipes/epic-alan-wake-2.recipe`'s `store-key:` matches 1-to-1.
- **Offline & command-line flags (`epic-alan-wake-2.md`):** Single-player, no anti-cheat, runs offline; `-EpicPortal` bypasses launcher bootstrap for base-game offline runs while `-epicuserid=Default-Epic-User` preserves gamepad input when launched outside the portal.

## 3. Five device questions owed on Strix Halo (`#450`)

Run `python3 tools/session/session.py run sessions/er-epic-launcher.toml` on the Strix Halo SteamOS machine to record the five measurements below read-only before changing `EPIC_STORE` from `NotBuilt` to active code:

### Question 1 — How Epic's official SteamOS launcher is installed and launched in Game Mode

- **What to check:** Whether Epic's SteamOS launcher installs as a SteamOS Non-Steam shortcut (`~/.local/share/Steam/userdata/<id>/config/shortcuts.vdf`) running under a Steam Proton runtime, a Flatpak, an AppImage, or a native SteamOS package; how it launches under Game Mode (`gamescope`); and what process tree and environment (`SteamAppId`, `SteamGameId`, `STEAM_COMPAT_DATA_PATH`) reach `AlanWake2.exe`.
- **Measured on Strix Halo:** `pending owner run of sessions/er-epic-launcher.toml on Strix Halo`

### Question 2 — Exact path to installed-game manifests (`*.item` / `LauncherInstalled.dat`) and `AppName`

- **What to check:** Exact host filesystem path(s) where Epic's SteamOS launcher records installed titles (`ProgramData/Epic/EpicGamesLauncher/Data/Manifests/*.item` and `ProgramData/Epic/UnrealEngineLauncher/LauncherInstalled.dat` inside a prefix, or a native Linux manifest directory), how Windows drive letters (`Z:\...` or `C:\...`) map back to host POSIX `install_dir` paths, and the exact `AppName` value for Alan Wake 2 (`AlanWake2` vs hex catalog id) plus `bIsIncompleteInstall` filtering.
- **Measured on Strix Halo:** `pending owner run of sessions/er-epic-launcher.toml on Strix Halo`

### Question 3 — Which Proton / Wine prefix `AlanWake2.exe` runs inside and where `renderer.ini` lives

- **What to check:** Whether `AlanWake2.exe` runs inside a shared Epic launcher Proton prefix (`compatdata/<launcher_id>/pfx`) or a dedicated per-game `compatdata/<game_id>/pfx` prefix, and the exact host path to `drive_c/users/steamuser/AppData/Local/Remedy/AlanWake2/renderer.ini` that `crates/engine/src/injectors/aw2.rs` backups and patches.
- **Measured on Strix Halo:** `pending owner run of sessions/er-epic-launcher.toml on Strix Halo`

### Question 4 — Per-game launch arguments / wrapper / environment configuration vs Proton `user_settings.py`

- **What to check:** Whether Epic's SteamOS launcher provides per-game command-line arguments, a wrapper command slot, or per-game environment variables (`WINEDLLOVERRIDES="version=n,b"`), where on disk that setting is stored, whether editing it while the launcher is open is clobbered on exit, and whether the Proton runtime executing `AlanWake2.exe` loads a `user_settings.py` file (and from which exact path).
- **Measured on Strix Halo:** `pending owner run of sessions/er-epic-launcher.toml on Strix Halo`

### Question 5 — Disposition of `crates/engine/src/epic_user_settings.rs`

- **What to check:** Based on Question 4:
  - **Keep & wire `epic_user_settings.rs`** if Epic's SteamOS launcher runs games through a Proton build reading `user_settings.py` (updating `user_settings_path` if the launcher's Proton reads `<proton_dir>/user_settings.py` or `~/.config/epic-proton/user_settings.py`, and ensuring `WINEDLLOVERRIDES="version=n,b"` reaches Wine so `<game_dir>/version.dll` loads on `DLL_PROCESS_ATTACH`).
  - **Replace the `user_settings.py` writer inside `EpicStore::{add_wrapper, remove_wrapper}`** if Epic's SteamOS launcher wraps games natively via per-game launcher config or Steam shortcut launch options (`flat3d-run %command%`), keeping the same `Store` trait contract and `undo::Journal` byte-exact rollback (M40, ruling 75).
- **Measured on Strix Halo:** `pending owner run of sessions/er-epic-launcher.toml on Strix Halo`

## 4. Follow-on implementation gate (`#386`, `#387`, `W2` `#293`, `W6` `#302`)

Once `sessions/er-epic-launcher.toml` fills the five rows above:

1. Implement `EpicStore::installed_games`, `EpicStore::add_wrapper`, and `EpicStore::remove_wrapper` against the verified manifest and wrapper files, replacing the three `NotBuilt` stubs in `crates/engine/src/epic_user_settings.rs` and updating `store_seam.rs`.
2. Wire `Aw2Route::apply` (`crates/engine/src/injectors/aw2.rs`) to resolve the Epic game folder and Proton prefix for `epic:AlanWake2`, staging `version.dll` (`tools/build-win.sh --aw2 --install`) and patching `renderer.ini` under `undo::Journal`.
3. Run `sessions/aw2-w3-w4-sbs.toml` on Strix Halo + Xreal One Pro glasses to verify `W2` (`#293`), `W3` (`#299`), `W4` (`#300`), and `W5` (`#301`) before promoting `recipes/epic-alan-wake-2.recipe` from `build` to `works-now` in `W7` (`#303`).
