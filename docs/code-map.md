# Code map (post-X1 architecture)

The execution plan is [docs/ROADMAP.md](ROADMAP.md), the product requirements are [SPEC.md](../SPEC.md), project terms are in [GLOSSARY.md](../GLOSSARY.md), and upstream/peer provenance is in [PEERS.md](../PEERS.md). Deep game-binary maps live under [spiderman2/spidy-core-map.md](spiderman2/spidy-core-map.md), [spiderman2/address-map.md](spiderman2/address-map.md) (with [sm2-clean-eyes.md](notes/sm2-clean-eyes.md)), and `docs/hooks/`.

## Architectural overview

**Host, display, and runtime model (rulings 1, 2, 56, 57, 60, 64, 67, 68, 70):**
- **Linux (SteamOS) host only:** Runs on the owner's Strix Halo SteamOS handheld in both Game Mode (`gamescope`) and Desktop Mode (KDE Plasma Wayland). CI runs on GitHub-hosted `ubuntu-24.04` runners (`dtolnay/rust-toolchain@1.95.0`, ruling 48).
- **Xreal One Pro glasses as a standard display:** Plugged in over USB-C DisplayPort Alt Mode (`card0-DP-1`). In normal mode the glasses advertise `1920x1080` @ 60/90/120 Hz; when switched to **3D mode** (Full SBS) on the glasses, the connector drops for ~1.87 s and reconnects advertising one `3840x1080` @ 60.00 Hz mode ([device-log.md](notes/device-log.md)). Screen size, distance, and spatial anchoring are handled on the glasses themselves; head movement never steers the game camera.
- **No daemon, no root, no viewer, no SteamVR:** There is no systemd background service, no `link.json` snapshot IPC, no `adb` or udev rules, no PipeWire/OpenXR `flat3d-viewer`, and no SteamVR runtime. Every stereo route renders left and right eye views directly into the game's own `3840x1080` frame (`0..1920` left eye, `1920..3840` right eye) with HUD and menus pinned at screen depth (~0 px disparity).
- **One Rust engine, one launch wrapper, two thin faces (rulings 39, 40, 62, 77):**
  - `crates/engine/` (package `flat3d-inject`) compiles the library `flat3d_inject`, the CLI binary `flat3d-inject`, and the Steam launch wrapper `flat3d-run`.
  - `crates/app/` (package `flat3d-app`) is a native `iced 0.14` Desktop Mode companion app with a custom SteamOS-native dark design system (`Setup`, `Glasses`, `Games`, `Logs`, persistent live glasses status bar, SBS-friendly 2D view mode, keyboard/gamepad navigation, and optional in-app tray/notifications while open — no background service) linking `flat3d-inject` directly by path.
  - `decky/` is a thin TypeScript QAM panel for Game Mode whose Python shim (`decky/main.py`) invokes `bin/flat3d-inject <command> --json` and calls `SteamClient` only for Steam launch options and the `3D Ready` collection.
- **Windows x64 game hooks cross-built on Linux (ruling 21):** In-process C++ stereo hook DLLs (the `SM2VR` fork for Spider-Man 2, the Decima camera hook for Death Stranding 2, the clean-room UE 4.18 `IStereoRendering` device for ACE COMBAT 7, the `threshold` DX12 evaluation harness for Control, the Glacier `ZKntSDK` plugin for 007 First Light) and Rust Windows helpers (`crates/uevr-inject/`, `games/alan-wake-2/proxy/`) cross-compile on Linux using `clang-cl` + `lld-link` (or `rustc --target x86_64-pc-windows-msvc` with `rust-lld`) against the `xwin` MSVC CRT and Windows SDK, then load inside Proton via `WINEDLLOVERRIDES`.

<a id="audit-2026-12-06"></a>

## Post-X1 baseline & Phase 1 architecture seams (rulings 61, 64, 73-77)

**X1 cleanup completed (`#428`, `#429`, `#430`, after git tag `quest-wivrn-last`):**
- **Removed in X1a (`#428`, ruling 61):** `link.rs`, `link/` (`adb.rs`, `wivrn.rs`, `quest_tether.rs`), `watch.rs`, `watch/`, `health.rs`, `setup.rs`, `face/{link_view.rs,link_model.rs,headset_view.rs}`, `crates/app/src/{headset_page.rs,view_headset.rs}`, `packaging/{flat3d-link.service,flat3d-quest.rules,build-tools.sh}`, CLI commands `start-3d`, `stop-3d`, `watch`, `snapshot`, `setup packages`, `setup install-apps`, `setup launch-env`, and `LinkState`/`LinkSnapshot`/`AdbSource`/`Zone`/`Health`/`LinkView`.
- **Removed in X1b (`#429`, ruling 64):** `crates/viewer/`, `crates/ui-layer/`, `packaging/VkLayer_FLAT3D_ui.json`, `crates/engine/src/{eye_view.rs,headsets.rs}`, `headsets/`, OpenXR env injection, and viewer sidecar spawning.
- **Removed in X1c (`#430`, rulings 62, 76):** `crates/engine/src/{heroic.rs,heroic_wrapper.rs}`, `crates/app/src/play_3d.rs`, `third_party/SpidyVR` submodule, `.gitmodules`, and the dead first wrapper path (`wrapper::prepare`, `wrapper::run`, `wrapper::exec_spec`), leaving one wrapper execution path (`prepare_with_route`, `run_with`, `exec_spec_with`).

**Five Phase 1 architecture seams (`A1`–`A5`, ruling 77) reshaping the surviving engine:**
1. **`X2` (`#431`) + `A1`/`X3` (`#432`) — Stateless display detection & one launch decision:** `glasses.rs` reads `/sys/class/drm/*/status`, `edid`, and `modes` against `displays/xreal-one-pro.display` (`not-connected`, `normal`, `3d`), feeding `launch_decision.rs` — the single source of truth queried by `flat3d-run`, `inject`, `face/rows.rs`, and `face/collection.rs`.
2. **`A2` (`#433`, `#434`) — Exact `route` key & route trait seam:** Recipes name their engine route with an exact `route:` id (ruling 74); each route module implements one `RouteHandler` trait (`id`, allowed settings, pins to fetch, `apply`, `undo`), retiring `injectors/port.rs`.
3. **`A3` (`#435`) — Unified change journal:** Replaces `UndoRecord`, `flat3d-env 1` files, `LaunchRecord`, and standalone `ini_patch` records with one atomic per-game `Journal` (`flat3d-journal 1`, ruling 75) that answers "already applied?" from `<data>/undo/*.txt` alone and reverses all file, folder, INI, and launch-option edits byte-for-byte (M40).
4. **`A4` (`#436`, `#437`) — Modular `steam/` & store seam:** Splits `steam.rs` into `steam/` submodules and introduces a `StoreKey`-keyed installed-game model (`steam:<appid>`, `epic:<app name>`), with Steam active now and Epic's official SteamOS launcher wired after `ER` (`#450`).
5. **`X4` + `A5` (`#438`–`#440`) — Direct engine-to-faces contract & table-driven CLI:** `crates/app` calls `flat3d_inject` Rust functions directly (no CLI subprocesses); `decky/src/types.ts` is generated/checked from `api.rs`; `cli::COMMANDS` drives parsing and dispatch directly.

## Post-X1 data-flow diagram

```mermaid
flowchart TD
    DRM["/sys/class/drm/card*-DP-*: status, edid, modes"] -->|"read at launch / UI poll"| Glasses["glasses.rs + displays/xreal-one-pro.display (X2 #431)"]
    SteamPlay["Steam Play button (Game Mode or Desktop Mode)"] --> Wrapper["flat3d-run %command% (crates/engine/src/bin/flat3d-run.rs)"]
    Wrapper -->|"calls"| EngineWrap["wrapper.rs: run_with + prepare_with_route"]
    Cfg["~/.config/flat3d/settings: per-game 3D switches"] -->|"read"| Decision["launch_decision.rs (A1 #432): 3D with route vs flat + reason"]
    RecFiles["recipes/*.recipe: store-keyed stereo metadata"] -->|"loaded by"| Rec["recipes.rs: load_recipes_keyed"]
    Glasses -->|"not-connected | normal | 3d"| Decision
    Rec -->|"Recipe + route settings"| Decision
    EngineWrap -->|"queries"| Decision
    Decision -->|"ThreeD: ensure_applied"| Inj["injectors.rs + route modules (uevr, geo11, sm2vr, decima, glacier, ac7, aw2)"]
    Decision -->|"Flat: undo 3D overrides if needed"| Journal["undo.rs + ini_patch.rs: atomic change journal (A3 #435)"]
    Inj -->|"records files, dirs, INI edits"| Journal
    Inj -->|"fetches sha256-verified pins"| Pins["injectors/fetch.rs + packaging/pins"]
    EngineWrap -->|"writes active session"| Runs["$XDG_RUNTIME_DIR/flat3d/runs/run-PID.txt + run.log"]
    EngineWrap -->|"execs %command% (3D hook env or unchanged flat)"| GameProc["Game under Proton (3840x1080 Full SBS in DX12/DX11 backbuffer)"]
    GameProc -->|"USB-C DP Alt Mode 3840x1080 @ 60 Hz"| Xreal["Xreal One Pro glasses (left half -> left eye, right half -> right eye)"]
    subgraph Faces["User Faces (no business logic in UI)"]
      App["crates/app/ — iced 0.14 Desktop Mode app: Setup, Glasses, Games, Logs"]
      Decky["decky/ — Game Mode QAM TS panel + main.py shim"]
    end
    App -->|"links flat3d_inject crate directly"| EngineCore["crates/engine/src/ (api.rs, catalog.rs, face/, status.rs, cli.rs)"]
    Decky -->|"flat3d-inject <cmd> --json"| CLI["cli.rs + cli/: single-line JSON Response<T>"]
    CLI --> EngineCore
    EngineCore --> Decision
    EngineCore --> SteamLib["steam.rs (A4 steam/): libraryfolders.vdf, ACF manifests, localconfig.vdf"]
    Decky -->|"SteamClient API"| SteamClient["SetAppLaunchOptions + 3D Ready collectionStore"]
    CrossBuild["cmake/clang-cl-xwin.cmake + tools/build-win.sh ($FLAT3D_BUILD_BOX)"] -->|"cross-compiles Windows x64 DLLs & .exe"| GameHooks["games/<game>/ + crates/uevr-inject/"]
    GameHooks -->|"loaded via WINEDLLOVERRIDES"| Inj
```

<!-- mv-map -->
- `inject/**` → `crates/engine/**`
- `app/**` → `crates/app/**`
- `cli_link.rs` → `cli/system.rs`
- `{collection,headset_view,link_view,toasts,view}.rs` → `face/`
- `tether/mod.rs` → `tether.rs`
- `watch.rs` → `watch/service.rs`, then frames/machine/files/run are split out; new `watch.rs` is facade-only.
<!-- /mv-map -->

## Parts

A part that is completely built in the post-X1 tree carries `present` in its Status cell (locked contract tests in `api_response.rs` and `recipe_load.rs` assert exact `| <path> | present |` substrings). Partially built items use `partly present (...)` or `stub (...)`, and upcoming Phase 1–3 modules use `planned (...)`.

| Path | Status | Owns | Musts |
|---|---|---|---|
| `crates/engine/` | present | Rust package `flat3d-inject`: library `flat3d_inject` plus binaries `flat3d-inject` (CLI / Decky JSON backend) and `flat3d-run` (Steam launch wrapper). Owns all catalog, recipe, display-state, route-application, undo, per-game stereo presets (`presets.rs`), Xreal One Pro host-control contract (`xreal_host.rs`), and face-presentation logic | M9, M11, M12, M24, M30, M35, M40, M41 |
| `crates/engine/src/store.rs`, `crates/engine/src/steam.rs`, `crates/engine/src/steam/library.rs`, `crates/engine/src/steam/localconfig.rs`, `crates/engine/src/steam/vdf.rs`, `crates/engine/src/steam/screenshots.rs` | present | `store.rs` (A4b `#437`): `StoreKey`-keyed `InstalledGame`, `Store` adapter trait (`id`, `installed_games`, `add_wrapper`, `remove_wrapper`), and `STORES` registry (`SteamStore` active; `EpicStore` reports `NotBuilt` until `ER` `#450`). `steam.rs` + `steam/` (A4a `#436`): `library.rs` (`libraryfolders.vdf`, `appmanifest_*.acf`, `installed_games`, `library_of`, `compatdata`), `vdf.rs` (KeyValues parser, span scanner, codec), `localconfig.rs` (span-preserving `localconfig.vdf` launch-option edits), `screenshots.rs` (stateless Steam screenshot discovery under `userdata/*/760/remote/<appid>/screenshots/`), and `SteamStore` | M9, M30 |
| `crates/engine/src/epic_user_settings.rs` | present | Single Epic Games Store module (`EpicStore` adapter + Proton `user_settings.py` marker-block writer/restorer at `~/.config/epic-proton/user_settings.py` backed by `undo::Journal`). Reports `NotBuilt` (`WP-31`) for SteamOS launcher discovery and wrapper attach/remove until `ER` (`#450`) lands (`#437`) | M9, M32 |
| `crates/engine/src/recipes.rs` | present | `parse_recipe`, `parse_recipe_keyed`, `check_recipe`, `load_recipes`, `load_recipes_keyed`, `find_recipe`, `route_settings`, and `check_route_settings`: parses, validates, and locates store-keyed (`steam:<appid>`, `epic:<app name>`) `recipes/*.recipe` files (`name` + eight stereo keys + optional exact `route:` id + per-route settings, `#433`, `#437`) | M9, M12, M20, M22, M31, M32, M38 |
| `crates/engine/src/glasses.rs`, `displays/xreal-one-pro.display` | present | Stateless Xreal One Pro display detector (`DrmReader` over `/sys/class/drm/*/status`, `edid`, and `modes`) and `.display` profile loader, returning `not-connected`, `normal` (`1920x1080`), or `3d` (`3840x1080` Full SBS) with no background service and no root | M34, M35 |
| `crates/engine/src/launch_decision.rs` | present | Single pure launch-decision function `decide(GlassesState, switch_on, Option<&Recipe>) -> LaunchDecision` (`ThreeD` with route vs `Flat` with typed `FlatReason` codes and wording), shared across `wrapper.rs`, `injectors.rs`, `face/rows.rs`, `face/collection.rs`, and `cli/view.rs` | M9, M30, M40 |
| `crates/engine/src/injectors.rs`, `crates/engine/src/injectors/fetch.rs`, `crates/engine/src/injectors/uevr.rs`, `crates/engine/src/injectors/uevr_profile.rs`, `crates/engine/src/injectors/geo11.rs`, `crates/engine/src/injectors/sm2vr.rs`, `crates/engine/src/injectors/decima.rs`, `crates/engine/src/injectors/glacier.rs`, `crates/engine/src/injectors/ac7.rs`, `crates/engine/src/injectors/aw2.rs` | present | Per-route `RouteHandler` trait seam and `ROUTES` registry (`find_route`, `check_injectable`, A2b `#434` / ruling 77), journal-only idempotent application (`ensure_applied`, `inject` via `undo::Journal::reusable_env`, zero `.env` files, A3 `#435`), and route modules (`port.rs` retired in `#434`): `fetch.rs` (SHA-256-verified downloads from `packaging/pins` plus `setup_fetch` cache pre-fetcher), `uevr.rs` + `uevr_profile.rs` (Proton prefix UEVR setup and `config.txt` merge), `geo11.rs` (direct `3840x1080` SBS Geo-11 + community fix placement and `d3dx.ini` patching, viewer sidecar removed in X1b `#429`), `sm2vr.rs` (`route: sm2vr-sbs` reversible `version.dll` + `sm2vr-sbs.ini` staging for Spider-Man 2, `#441`), `decima.rs` (`route: decima` reversible `version.dll` + `flat3d-decima.ini` staging for Death Stranding 2, `#448`), `glacier.rs` (`route: glacier` reversible `Retail/dinput8.dll` + `flat3d-glacier.ini` staging for 007 First Light, `#298`), `ac7.rs` (`route: ac7-sbs` reversible clean-room UE 4.18 `version.dll` + `flat3d-ac7.ini` staging for ACE COMBAT 7, `#41`), and `aw2.rs` (reversible `renderer.ini` and `version.dll` proxy setup for Alan Wake 2) | M7, M8, M9, M12, M20-M22, M31, M32, M38, M40 |
| `crates/engine/src/undo.rs`, `crates/engine/src/ini_patch.rs` | present | `undo.rs`: unified atomic change `Journal` (`flat3d-journal 1` at `<data>/undo/<appid>.txt` or `<data>/undo/epic-<app_name>.txt`; legacy `flat3d-undo 1` rejected per ruling 75), `AppliedRoute`, `JournalEntry` (`CreatedFile`, `ReplacedFile`, `CreatedDir`, `IniPatch`, `LaunchOptions`), `undo_actions`, `write_journal`, `save_record`, `rollback`, `put_back`, `undo_route_changes`, and `undo_game` (`#435`). `ini_patch.rs`: pure byte-exact reversible INI key patcher (`IniEdit`, `PatchRecord`, `apply_over`, `restore`) wired directly into `Journal::patch_ini` | M9, M40 |
| `crates/engine/src/launch_options.rs` | present | `add_wrapper`, `add_wrapper_at`, `remove_wrapper`, `has_wrapper`, `save_record`, `read_record`, and `LaunchRecord`: composes and strips `flat3d-run` inside Steam launch-option strings while preserving existing user wrappers/flags (such as `mangohud` or `-nolauncher`), persisting `LaunchOptions` inside `<data>/undo/<appid>.txt` for clean uninstall (`#435`) | M30 |
| `crates/engine/src/switches.rs` | present | `Settings` (`game_on`, `set_game`, `read_settings`, `write_settings`) in `~/.config/flat3d/settings`: stores per-game 3D switch overrides (switches default to `on`; only `off` games are written, and unknown legacy keys are skipped safely) | M9, M11, M24, M30 |
| `crates/engine/src/live_control.rs` | present | Per-game live 3D control record (`flat3d-live 1` at `<data>/live/steam-<appid>.txt` or `<data>/live/epic-<name>.txt`, `SPEC.md` M41, ruling 79): `LiveControl` (`depth` from `0` to the recipe's `depth-max`, `stereo_3d`, `sbs`, monotonic `seq`), [`clamp`], `record_path`, `wine_path`, `state`, `set`, and `launch_env` passing the record's Wine `Z:` path and saved depth to the running route with no background service | M41 |
| `crates/engine/src/runs.rs`, `crates/engine/src/state.rs` | present | `runs.rs`: `RunRecord` (`$XDG_RUNTIME_DIR/flat3d/runs/run-<pid>.txt`) recording `appid`, `pid`, and `mode` (`3d` or `flat`) per active game launch. `state.rs`: runtime `state_dir`, `runs_dir`, and `run_record_path` helpers (Quest link-snapshot and request-file IPC removed in X1a `#428`) | M9, M40 |
| `crates/engine/src/wrapper.rs` | present | Single post-X1c launch-wrapper pipeline (`plan`, `prepare_with_route`, `exec_spec_with`, `run_with`, `merge_dll_overrides`): evaluates 3D vs flat at launch, applies the route through `injectors::ensure_applied` (or restores persistent 3D overrides via `undo::undo_route_changes` on flat launches per M40), merges `WINEDLLOVERRIDES`, writes `runs/run-<pid>.txt` and `~/.local/state/flat3d/run.log`, and always invokes the game launcher even on IO/route errors (falling back to unmodified flat launch). Rewired to `glasses.rs` + `launch_decision.rs` in A1/X3 (`#432`) | M9, M30, M40 |
| `crates/engine/src/bin/flat3d-run.rs` | present | Steam launch-option binary (`flat3d-run %command%`): reads `SteamAppId` (`#437`), invokes `wrapper::run_with`, and `exec`s the target game argv directly without a shell | M9, M30 |
| `crates/engine/src/install.rs` | present | Host installation and uninstallation (`install_plan`, `uninstall_plan`, `execute`, `execute_uninstall`): installs `flat3d-inject` and `flat3d-run` into `~/.local/bin/` and copies shipped `recipes/`, `displays/` (X2 `#431`), and `systems/` into `~/.local/share/flat3d/` with an atomic `installed.txt` manifest; `uninstall` removes installed files and restores recorded Steam launch options. Needs no root (systemd link unit, `adb`, udev rule, viewer, and Vulkan UI layer removed in X1a/X1b) | M24, M30 |
| `crates/engine/src/systems.rs`, `systems/README.md`, `systems/steamos-strix-halo.system` | present | Hardware/OS profile loader (`parse_system`, `check_system`, `load_systems`, `find_system`, `detect`): matches `/etc/os-release` and GPU identity against `systems/*.system` (starting with `steamos-strix-halo.system`, trimmed of `wivrn-install` in X1a `#428`) so `doctor` surfaces known SteamOS/driver notes without turning the report red | M24 |
| `crates/engine/src/api.rs` | present | Canonical `serde` types shared by the `iced` app (as Rust structs) and the Decky QAM panel (via `--json`): `Response<T>`, `ApiError`, `ERROR_CODES`, `error_help`, `Game`, `Recipe`, `GameRow`, `InjectResult`, `UndoResult`, `SwitchState`, `LaunchText`, `CollectionPlan`, `LogLines`, `SetupReport`, `DoctorCheck`, `DoctorReport`, `StatusReport`, `GlassesState` (`#431`), and `XrayReport` (`ComfortVerdict`, `TileZone`) | M9, M11, M12, M24 |
| `crates/engine/src/lib.rs`, `crates/engine/src/catalog.rs`, `crates/engine/src/exec.rs`, `crates/engine/src/fsx.rs`, `crates/engine/src/paths.rs`, `crates/engine/src/sys.rs`, `crates/engine/src/testing.rs` | present | `lib.rs`: crate root and `NotBuilt`; `catalog.rs`: joins installed store games with `recipes/`; `exec.rs`: `CommandRunner` and `LinkRunner` process-execution trait seams (enforced by `tests/architecture.rs`); `fsx.rs`: atomic file writes and line appends; `paths.rs`: `EnginePaths` resolving `$FLAT3D_SRC_DIR`, XDG data/config/state/runtime dirs, and search paths; `sys.rs`: UID and clock helpers; `testing.rs`: `FakeRunner` test double | M9, M24 |
| `crates/engine/src/cli.rs`, `crates/engine/src/cli/system.rs`, `crates/engine/src/cli/view.rs`, `crates/engine/src/cli/doctor.rs`, `crates/engine/src/main.rs` | present | Table-driven CLI (`COMMANDS` registry where every `CommandSpec` row carries its `parse` and `run` function pointers, A5 `#440`), `parse_any`, `dispatch`, `execute_with`, `render` (`Response<T>` single-line JSON vs human text), `exit_code`, and `doctor` exit-code hook (`ok: false` -> exit `1`). `cli.rs` handles `list`, `inject`, `status`, `undo`, `switch get\|set`, and `setup fetch` directly; submodules cover `system.rs` (`install`, `uninstall`, `run`), `view.rs` (`rows`, `launch`, `collection`, `logs`, `xray`), and `doctor.rs` (`doctor` and `doctor_report`: ordered `glasses`, `displays`, `wrapper`, `steam`, active-route `pins`, active-UEVR `injector`, and `system` checks, `#315`) | M9, M11, M24, M30, M35 |
| `crates/engine/src/status.rs`, `crates/engine/src/face.rs`, `crates/engine/src/face/desktop.rs`, `crates/engine/src/face/rows.rs`, `crates/engine/src/face/collection.rs`, `crates/engine/src/face/logs.rs`, `crates/engine/src/face/xray.rs`, `crates/engine/src/stereo_xray/` | present | Shared UI presentation rules so neither face duplicates domain logic: `status.rs` (`STATUSES` readiness tiers, sort order, filters), `face.rs` (`status_label` and `status_colour`, `#440`), expanded `desktop.rs` (Desktop Mode window/tab/button copy, guided onboarding, glasses banner labels, M40 mid-game mode-change restart notices, active run probe, SBS calibration and Xreal host-control copy, tray status, desktop notifications, and diagnostics bundle export, `#438`), `rows.rs` (`GameRow`, `game_rows` with `plays_3d` and `flat_reason`), `collection.rs` (`COLLECTION_NAME = "3D Ready"`, `three_d_ready_appids`, `collection_diff`), and `logs.rs` (`read_logs`, `is_error_line` over `run.log`); paired with engine-side `presets.rs` (per-game stereo presets store) `xreal_host.rs` (Xreal One Pro host-control contract), `stereo_xray/` (zero-dependency PNG/BMP/PPM decoder and 24x14 Full-SBS disparity, comfort-ceiling, HUD alignment, eye-swap, L/R sync, and Auto-Depth analyzer), and `face/xray.rs` (Stereo Comfort X-Ray UI copy and diagnostics section formatter) | M11, M24, M30, M40, M41 |
| `crates/app/`, `crates/app/src/` | present | Native Desktop Mode companion app (`iced` 0.14, Elm-style pure `update` returning `Effect`s, I/O isolated in `crates/app/src/engine.rs` with zero `Command::new` subprocesses and zero hardcoded UI sentences, enforced by `app-io`, `app_wiring.rs`, and `architecture.rs`, `#438`). Modules: `theme.rs` (custom SteamOS-native dark design system), `gamepad.rs` (keyboard and Linux joystick navigation), `setup_page.rs` + `view_setup.rs` (**Setup**: guided first-run onboarding and `doctor` checks with fix hints), `glasses_page.rs` + `view_glasses_page.rs` (**Glasses**: connected display profile/connector diagnostics, built-in SBS stereo calibration test pattern, Xreal One Pro host controls, plus `xray_page.rs` + `view_xray.rs` Stereo Comfort X-Ray heatmap and Auto-Depth tuner), `games_page.rs` + `view_games.rs` (**Games**: game cards with store badge, cover-art tile, status pill, per-game 3D and SBS switches, live M41 depth slider via `flat3d_inject::live_control` (`#504`), stereo presets save/switch/reset, 3D/flat reason, and Undo), `logs_page.rs` + `view_logs.rs` (**Logs**: search, errors-only filter, live tail, copy, and diagnostics bundle export), plus persistent live glasses status bar with M40 mid-game restart guidance banner, SBS-friendly 2D view mode readable in 3D glasses, and optional in-app tray/KDE menu-bar indicator and desktop notification effects in `lib.rs`/`main.rs`/`engine.rs` (active only while open, no background service) via direct `flat3d_inject` library calls | M24, M40, M41 |
| `decky/`, `decky/main.py`, `decky/src/`, `tools/decky/gen_types.py` | present | Game Mode Decky Loader plugin (`#439`): `decky/main.py` is an asyncio subprocess shim invoking `bin/flat3d-inject <args> --json` with timeout and JSON-envelope recovery; `decky/src/` (`index.tsx`, `panel.tsx`, `engine.ts`, `types.ts`, `launch.ts`, `collection.ts`) renders live glasses state plus `works-now` per-game 3D switches, per-game `xray` QAM comfort check + one-click safe depth action (`engine.ts` `xray()` + `panel.tsx` wired to `control set --depth`), fetches the `"3D Ready"` collection name from the engine, and syncs `SteamClient.Apps.SetAppLaunchOptions` and `collectionStore`; `tools/decky/gen_types.py` generates and verifies `decky/src/types.ts` directly from `crates/engine/src/api.rs` (`tools/check.sh --only decky`) | M11, M30 |
| `packaging/pins`, `packaging/pin.sh`, `packaging/lib.sh`, `packaging/build-appimage.sh`, `packaging/build-decky.sh`, `packaging/AppRun`, `packaging/flat3d.desktop`, `packaging/flat3d.svg` | present | Reproducible release builders and SHA-256 download pins (`packaging/pins`, updated via `packaging/pin.sh`). Post-X1 removes `flat3d-link.service`, `flat3d-quest.rules`, `build-tools.sh`, and `VkLayer_FLAT3D_ui.json`, packaging only `flat3d-app`, `flat3d-inject`, `flat3d-run`, and shipped data folders (`recipes/`, `displays/`, `systems/`) into `dist/Flat_to_3D-x86_64.AppImage` and `dist/flat-to-3d.zip` | M11, M24, M30 |
| `recipes/`, `recipes/README.md`, `recipes/2651280-spider-man-2.recipe`, `recipes/3280350-death-stranding-2.recipe`, `recipes/3768760-007-first-light.recipe`, `recipes/502500-ace-combat-7.recipe`, `recipes/870780-control.recipe`, `recipes/epic-alan-wake-2.recipe` | partly present (6 of 6 recipes in repo at `build` status) | Canonical shipped recipe directory: holds `build`-status recipes for all six target games — Spider-Man 2 (`2651280`, `route: sm2vr-sbs`, `#441`), DEATH STRANDING 2: ON THE BEACH (`3280350`, `route: decima`, `#448`), 007 First Light (`3768760`, `route: glacier`, `#298`), ACE COMBAT 7: SKIES UNKNOWN (`502500`, `route: ac7-sbs`, `#41`), Control Ultimate Edition (`870780`, `route: geo11` per `M21`/`M22` while DX12 `threshold` is evaluated in `#451`), and Alan Wake 2 (`epic:AlanWake2`, `route: aw2`, `#299`–`#301`); each promotes to `works-now` after on-device hardware verification | M12, M20, M22, M31, M32, M38 |
| `games/spiderman2/`, `games/spiderman2/CMakeLists.txt`, `games/spiderman2/map.toml` | partly present (verified address map + OpenXR-free SM2VR C++20 fork built in S2 `#441`; S3-S5 hardware soak pending) | Verified/mapped symbol table (`map.toml`) for `Spider-Man2.exe` (v2.810.0.0, build `24651585`) plus the OpenXR-free C++20 `howesjamie5-code/SM2VR` fork (`version.dll` via `tools/build-spidy.sh`), `HEROVR` v0.0.83 zero-RVA Halton(2,3) TAA / bloom gates, and `threshold` `3840x1080` DX12 Full-SBS compositor (`#441`, `#442`) | M2, M7, M8, M12 |
| `games/death-stranding-2/`, `games/death-stranding-2/CMakeLists.txt` | partly present (D2 C++20 `version.dll` proxy in repo; D1/DR/D3-D5 on-device verification pending) | Decima DX12 `version.dll` proxy (`clang-cl` + `lld-link` + `xwin` via `tools/build-win.sh --ds2`), Ruling-52 pattern-scanned `StreamingManager` / `CameraState` lateral IPD & frustum convergence shift (`F8` / `F9`), per-eye temporal history cache, and `3840x1080` Full-SBS DXGI `Present` staging (`#444`, `#445`) | M36, M37, M38 |
| `games/the-alters/`, `games/the-alters/CMakeLists.txt` | partly present (first milestone in repo; device run pending) | The Alters UE5 DX12 `dxgi.dll` proxy (`tools/build-win.sh --alters`): with `-emulatestereo`, copies `FFakeStereoRenderingDevice`'s vtable and replaces slot 11 `CalculateStereoViewOffset` (IPD eye offset) and slot 12 `GetStereoProjectionMatrix` (game FOV, off-axis convergence); `F9` toggles ours/original, `F8` swaps eyes; `flat3d-alters.ini`, `flat3d-alters.log` (`#490`) | — |
| `games/007-first-light/`, `games/007-first-light/CMakeLists.txt` | partly present (F2-F5 C++20 `dinput8.dll` plugin in repo; on-device F2-F6 verification pending) | `OrfeasZ/ZKntSDK`-modeled `Retail/dinput8.dll` plugin (`tools/build-win.sh --007`) activating Glacier's `ZRenderVRDeviceDummy` in `stereo3d` mode (`FR` `#288` verified hooks), locking identity HMD pose, enforcing `#290` WinSock offline mode, compositing `3840x1080` Full SBS into the DX12 swapchain (`#291`, `#294`–`#296`, `#298`), and polling the per-game `flat3d-live 1` control record for a live depth, 3D switch and SBS switch (`src/live_control.cpp`, `include/glaciersbs/live_control.hpp`, `#505`) | M31, M41 |
| `games/ace-combat-7/`, `games/ace-combat-7/CMakeLists.txt` | partly present (A2 clean-room C++20 `version.dll` UE 4.18 `IStereoRendering` device in repo; A2/A3 on-device sortie pending) | Clean-room GPL-3.0 Windows x64 `version.dll` proxy (`clang-cl` + `lld-link` + `xwin` via `tools/build-win.sh --ac7`), SteamStub 3.1 post-unpack Ruling-52 pattern gate (`AR` `#286`), 24-slot `UEngine::StereoRenderingDevice` (`GEngine + 0xAC8`) `3840x1080` Full-SBS view splitter, `world_scale` baseline (`F8` / `F9`), and UE 4.18 reversed-Z converged projection (`#41`, `#47`) | M20 |
| `games/control/`, `games/control/CMakeLists.txt` | partly present (Quiver-free C++20 `threshold` DX12 `version.dll` evaluation harness built for `#451`; `g1-geo11` vs `g1b-control-threshold` hardware comparison pending) | Quiver-free MIT/GPL-3.0 `version.dll` proxy (`tools/build-win.sh --control`) wrapping `third_party/threshold-sbs/` (`3840x1080` borderless window `1920x1080` aspect spoof, `x mod 1920` mouse remap, D3D12 command-list `[0..1920)`/`[1920..3840)` viewports, `+1920 px` CoherentUIGT HUD draw replay, and `history_mask = 63` per-eye temporal history) for `#451` owner evaluation alongside `route: geo11` | M21, M22 |
| `games/alan-wake-2/proxy/` | partly present (Ruling-52 Northlight stereo proxy built; `#450` + W2-W7 hardware verification pending) | Rust `cdylib`/`rlib` (`flat3d-aw2-proxy`, cross-built to `version.dll` via `tools/build-win.sh --aw2`): 17-export System32 `version.dll` forwarder (`#293`), SHA-256 + 8-row `WR` (`#289`) signature gate (`patterns.rs`), Northlight `rend::View` double/float camera & frustum shift (`#299`), Ruling-44 alternate-eye per-eye `prev_view` & `3840x1080` Full-SBS retainer (`#300`, removed by ruling 78, #497), and `renderWorldInternal` screen-depth HUD/video scope gate (`#301`) | M32 |
| `crates/uevr-inject/` | present | `flat3d-uevr-inject.exe`: standalone Windows x64 DLL injector run inside Proton prefixes, cross-built by `tools/build-win.sh` (`cargo clippy --target x86_64-pc-windows-msvc` gated in CI) | M20 |
| `cmake/clang-cl-xwin.cmake`, `tools/build-win.sh`, `tools/build-spidy.sh`, `tools/check.sh`, `tools/locked-test.sh` | present | `clang-cl-xwin.cmake`: CMake toolchain for Linux->Windows x64 C++ DLLs via `clang-cl` + `lld-link` + `xwin`; `build-win.sh`: cross-builds Windows targets (`flat3d-uevr-inject.exe`, `--ds2` Decima `version.dll`, `--007` Glacier `dinput8.dll`, `--ac7` ACE COMBAT 7 `version.dll`, `--control` Northlight `threshold` `version.dll`, `--aw2` Northlight `version.dll`, `--alters` The Alters UE5 `dxgi.dll`, and `--sm2` delegation) and manages `xwin` SDK splat; `build-spidy.sh`: OpenXR-free CMake Ninja driver and PE import table verifier for `games/spiderman2` (`#441`); `check.sh`: unified Rust/Python/Decky CI gate; `locked-test.sh`: locked-test SHA-256 verifier | all |
| `tools/docs/`, `tools/pm/`, `tools/session/`, `tools/stereo/`, `tools/re/`, `tools/rd-trigger/`, `sessions/` | present | `docs/check.py`: read-only documentation linter (8 rules); `pm/issues_report.py`: issue/WP scope checker; `session/session.py` + `sessions/*.toml`: interactive on-device verification runner; `stereo/{fps.py,disparity.py}`: real-fps and left/right pixel-disparity gates; `re/{analyze.sh,exe_id.py,fill_map.py,test_sm2_sbs.py,test_ds2_decima.py,test_007_glacier.py,test_007_live_control.py,test_ac7_sbs.py,test_control_sbs.py,test_aw2_northlight.py}`: PE identity, address-map automation, and Ruling 52 SM2/DS2/007/AC7/Control/AW2 stereo verification; `rd-trigger/`: RenderDoc capture trigger helper | all |
| `tools/research/`, `tools/xmatch/`, `tools/ghidra/` | present | Binary analysis suite: RTTI vtable/type discovery (`discover_render_types.py`, `find_method_owners.py`), masked byte-pattern + control-flow matcher (`xmatch/`), and memory-guarded headless Ghidra scripts (`headless.sh`, `DecompileAt.java`, `ExportVtMatches.java`) | M7, M31, M32, M37 |
| `crates/engine/tests/`, `crates/engine/tests/fixtures/recipe-seeds/` | present | Integration, architecture-seam, and locked contract tests; `recipe-seeds/` holds pre-`works-now` seed fixtures for route/pin lint checks (`recipe_seeds.rs`) | all |
| `.github/workflows/check.yml`, `.github/workflows/appimage.yml` | present | GitHub-hosted `ubuntu-24.04` CI workflows: `check.yml` runs `tools/check.sh --ci --only rust\|py\|decky` in parallel; `appimage.yml` builds and verifies `Flat_to_3D-x86_64.AppImage` | all |
| `docs/`, `docs/hooks/`, `docs/spiderman2/`, `docs/notes/` | present | Binding owner rulings (`docs/notes/DECISIONS.md`), hardware test evidence (`docs/notes/device-log.md`, `docs/notes/evidence/2026-12-06-glasses/`), verified per-game hook maps (`docs/hooks/*.md`, `docs/spiderman2/address-map.md`), and per-game research reports | all |

## Commands

Entries match `cli::COMMANDS` in `crates/engine/src/cli.rs` (consolidated in A5 `#440`: every `CommandSpec` row carries its own `parse` and `run` function pointers directly, pass-through CLI files are retired, and `switch get\|set` leaves `cli/system.rs`). Quest link-daemon commands (`start-3d`, `stop-3d`, `watch`, `snapshot`, `setup packages`, `setup install-apps`, `setup launch-env`) and `setting` were removed in X1a (`#428`). Every remaining command accepts `--json` (except `run`, which `exec`s the game process directly).

| Command | Group | Module | JSON (`api.rs` type) | Effects | Notes |
|---|---|---|---|---|---|
| `list` | Engine | `cli.rs` | `Game (array)` | ReadOnly | Installed catalog joined with `recipes/` |
| `inject` | Engine | `cli.rs` | `InjectResult` | WritesFiles, RunsCommands | Manual route apply for testing (`flat3d-run` calls `ensure_applied` automatically) |
| `status` | Engine | `cli.rs` | `StatusReport` | ReadOnly | Reports `glasses: "not-connected" \| "normal" \| "3d"` from `/sys/class/drm` and `displays/*.display` (X2 `#431`) |
| `undo` | Engine | `cli.rs` | `UndoResult` | WritesFiles | Restores all journaled route changes for `<appid>` / `<store-key>` |
| `install` | System | `cli/system.rs` | `InstallReport` | WritesFiles, RunsCommands | Copies `flat3d-inject`, `flat3d-run`, `recipes/`, `displays/`, `systems/` into `~/.local/` |
| `uninstall` | System | `cli/system.rs` | `InstallReport` | WritesFiles, RunsCommands | Removes installed files and strips recorded `flat3d-run` launch options |
| `switch get` | Switch | `cli.rs` | `SwitchState` | ReadOnly | Reads per-game 3D switch (`<appid>`, default `true`) |
| `switch set` | Switch | `cli.rs` | `SwitchState` | WritesFiles | Writes per-game 3D switch (`<appid> on\|off`) in `~/.config/flat3d/settings` |
| `control get` | Control | `cli.rs` | `LiveControlState` | ReadOnly | Reads a game's live 3D control record (`<game>` is an appid or a store key) |
| `control set` | Control | `cli.rs` | `LiveControlState` | WritesFiles | Sets a game's depth / `stereo_3d` / `sbs` in `<data>/live/<key>.txt` and bumps the change counter |
| `glasses mode` | Glasses | `cli.rs` | `StatusReport` | WritesFiles | Switches connected Xreal glasses between `2d` (`1920x1080`) and `3d` (`3840x1080`) over USB (`169.254.2.1:52999`) |
| `run` | System | `cli/system.rs` | — | WritesFiles, RunsCommands | `run <appid> -- <command...>`: same execution pipeline as `flat3d-run` |
| `rows` | View | `cli/view.rs` | `GameRow (array)` | ReadOnly | Sorted, filtered game rows with status colours, switch state, and `flat_reason` |
| `launch` | View | `cli/view.rs` | `LaunchText` | WritesFiles | `launch add\|remove [--appid <appid>] --options <string>`; records original options on `add` |
| `collection` | View | `cli/view.rs` | `CollectionPlan` | ReadOnly | Computes `3D Ready` Steam collection diff (`wanted`, `add`, `remove`) |
| `logs` | View | `cli/view.rs` | `LogLines` | ReadOnly | Reads newest lines from `~/.local/state/flat3d/run.log` (`--limit <n>`) |
| `xray` | View | `cli/view.rs` | `XrayReport` | ReadOnly | `[path] [--appid <appid>] [--ceiling-deg <deg>]`: analyzes a Full-SBS screenshot (or newest Steam screenshot) for stereo comfort and safe M41 depth |
| `setup fetch` | Setup | `cli.rs` | `SetupReport` | WritesFiles, RunsCommands | Downloads and SHA-256-verifies `<key>` from `packaging/pins` into cache (`injectors::fetch::setup_fetch`) |
| `doctor` | Doctor | `cli/doctor.rs` | `DoctorReport` | Probes | Read-only readiness checks with runnable fixes; exits `1` when `ok: false` |

Binaries that do not go through `cli::parse_any`:
- `flat3d-run %command%` (`crates/engine/src/bin/flat3d-run.rs`): Steam launch-option wrapper; reads `SteamAppId`, runs `wrapper::run_with`, and `exec`s the game process directly.
- `flat3d-app` (`crates/app/src/main.rs`): Desktop Mode `iced` GUI executable (`Dimensions`) bundled inside `Dimensions-x86_64.AppImage`.
- `flat3d-uevr-inject.exe` (`crates/uevr-inject/src/main.rs`): Windows x64 helper run inside Proton for UEVR injection (`crates/uevr-inject/src/args.rs`).

## API shape (`crates/engine/src/api.rs`)

`api.rs` owns the eight error codes and `error_help`; this table copies those values word for word (locked by `crates/engine/tests/code_map_errors.rs` and `crates/engine/tests/api_response.rs`). Exit codes come from `cli::exit_code`.

| Code | Exit | Retryable | Fix (`api::error_help`) |
|---|---:|---|---|
| `usage` | 2 | no | check the command against the usage line in the message |
| `not-built` | 2 | no | this part is not built yet; the message names the work package that builds it |
| `not-found` | 1 | no | check the name or path in the message; `flat3d-inject list` shows the installed games |
| `bad-recipe` | 1 | no | fix the recipe file named in the message |
| `refused` | 1 | no | do what the message names first, then run the command again |
| `link-not-ready` | 1 | yes | `systemctl --user restart flat3d-link.service` |
| `command-failed` | 1 | yes | check the command named in the message, then run it again |
| `io` | 1 | yes | check the path in the message, then run the command again |

Every `flat3d-inject <command> --json` prints **one line** containing one JSON `Response<T>` envelope:

```json
{"ok": true,  "command": "list", "data": [ ... ]}
{"ok": false, "command": "list", "error": {"code": "not-built", "message": "not built yet: ..."}}
```

`data` is omitted on failure and `error` on success. Invalid CLI syntax outputs `"command": ""` with code `usage` (exit `2`). Without `--json`, data prints to `stdout` and errors print to `stderr` as `error: <message>`.

### Core JSON types (post-X1 + X2)

| Type | Keys |
|---|---|
| `GlassesState` (X2 `#431`) | string enum: `"not-connected"`, `"normal"`, `"3d"` |
| `Game` | `appid` (`0` for non-Steam stores), `store_key` (`"steam:<appid>"` or `"epic:<app name>"`, `#437`), `name`, `install_dir`, `status` (`stereo-status`, or `"untested"` when no recipe exists), `has_recipe` (bool) |
| `Recipe` | `appid`, `name`, `status`, `route`, `engine`, `api`, `mod_url`, `free`, `safe`, `checked` |
| `GameRow` | `appid`, `name`, `status`, `status_label`, `status_colour` (hex), `has_recipe` (bool), `switch_on` (bool), `plays_3d` (bool), `flat_reason` (string or `null`), `depth`, `depth_min`, `depth_max`, `depth_default`, `stereo_3d` (bool), `sbs` (bool), `control_seq` |
| `InjectResult` | `appid`, `route`, `launched` (bool), `summary` |
| `UndoResult` | `appid`, `restored` (array of reversed step descriptions), `summary` |
| `SwitchState` | `appid`, `on` (bool) |
| `LiveControlState` | `store_key`, `depth` (`0` is flat), `stereo_3d` (bool), `sbs` (bool), `seq` (monotonic change counter) |
| `LaunchText` | `options` (composed or stripped Steam launch-options string) |
| `CollectionPlan` | `name` (`"3D Ready"`), `wanted` (array of appids), `add`, `remove` |
| `LogLines` | `lines` (newest first, blank lines dropped), `text` (joined copyable text) |
| `XrayReport` | `source_path`, `width`, `height`, `grid_cols`, `grid_rows`, `tiles` (array of `TileZone`: `"hud-plane"`, `"safe-depth"`, `"near-limit"`, `"diverged"`, `"mismatch"`), `p5_px`, `p50_px`, `p95_px`, `max_far_px`, `hud_disparity_px`, `hud_aligned` (bool), `eyes_swapped` (bool), `lr_sync_score`, `ceiling_deg`, `ceiling_px`, `verdict` (`ComfortVerdict`: `"comfortable"`, `"near-limit"`, `"diverged"`, `"swapped-eyes"`, `"desynced"`), `recommended_depth` (number or `null`); returned by `flat3d-inject xray`, re-exported from `crates/engine/src/stereo_xray/mod.rs` through `api.rs` and generated into `decky/src/types.ts` |
| `InstallReport` | `written` (array of installed/removed paths), `ran` (array of commands), `summary` |
| `SetupReport` | `steps` (array of completed fetch steps), `summary` |
| `DoctorCheck` | `name`, `ok` (bool), `detail`, `fix` (empty when `ok` is `true`, runnable command otherwise) |
| `DoctorReport` | `ok` (bool, logical AND of all checks), `checks` (array of `DoctorCheck`) |
| `ApiError` | `code` (one of the eight `ERROR_CODES`), `message` |

### Post-X1 host paths & files

With the link daemon deleted, all state is stateless sysfs probing plus atomic file writes (write `.tmp`, `chmod`, `rename`):

| Path | Writer | Readers | Holds |
|---|---|---|---|
| `/sys/class/drm/card*-DP-*/{status,edid,modes}` | Linux kernel DRM | `glasses.rs` (`status`, `doctor`, `flat3d-run`, both faces) | Live Xreal One Pro connection and `1920x1080` (normal) vs `3840x1080` (3D mode) timings |
| `~/.local/bin/{flat3d-inject,flat3d-run}` | `flat3d-inject install` | Steam (`flat3d-run %command%`), user shell | Installed Linux engine CLI and Steam launch wrapper |
| `~/.local/share/flat3d/{recipes,displays,systems}/` | `flat3d-inject install` | `crates/engine` (`$FLAT3D_SRC_DIR` searched first, then here) | Shipped `.recipe`, `.display`, and `.system` data files |
| `~/.local/share/flat3d/undo/` | `ensure_applied`, `inject`, `launch add`, `flat3d-run` | `ensure_applied`, `flat3d-run`, `undo`, `uninstall` | Unified `flat3d-journal 1` change journals (`<appid>.txt`, `epic-<app_name>.txt`) holding active route metadata/env, file backups, created dirs, INI key patches, and launch options (`#435`) |
| `~/.cache/flat3d/` | `setup fetch`, `ensure_applied` | route modules (`uevr.rs`, `geo11.rs`) | SHA-256-verified downloaded archives and unpacked route payloads |
| `~/.config/flat3d/settings` | `switch set` (and `crates/app` / Decky) | `flat3d-run`, `rows`, `collection`, both faces | Per-game 3D switches (`game-off\t<id>` lines; default is `on`) |
| `~/.local/share/flat3d/live/` | `control set` (and `crates/app` / Decky) | `flat3d-run` (passed to the route through Wine's `Z:` drive), `rows`, `control get`, both faces | One `flat3d-live 1` record per game (`depth`, `stereo_3d`, `sbs`, monotonic `seq`, `SPEC.md` M41) |
| `~/.local/state/flat3d/run.log` | `flat3d-run` | `logs` CLI, Desktop `Logs` tab | Timestamped `appid`, `pid`, 3D route or flat fallback reason per launch |
| `$XDG_RUNTIME_DIR/flat3d/runs/run-<pid>.txt` | `flat3d-run` | engine diagnostics | Active launch record (`appid`, `pid`, `mode`, flat `reason`/`note`) |
| `$FLAT3D_RE_HOME` | owner / `tools/re/` | `tools/ghidra/`, `tools/xmatch/`, `tools/research/` | Local game executable copies and Ghidra projects (never in git) |

## End-to-end build, cross-compile & SteamOS packaging walkthrough

### 1. Local & CI verification gate (`tools/check.sh`)

Run from the repository root before every commit or PR:

```bash
tools/check.sh
```

`tools/check.sh` runs three isolated gate groups (matching `.github/workflows/check.yml`):
- `tools/check.sh --only rust`: `cargo fmt --all --check`, `cargo clippy --locked --workspace --all-targets -- -D warnings`, Windows target clippy (`x86_64-pc-windows-msvc` for `flat3d-uevr-inject` and `flat3d-aw2-proxy`), `cargo test --locked --workspace`, `Cargo.lock` cleanliness, and `app-io` (verifies `crates/app/src/*.rs` performs zero `std::fs`/`std::process`/`std::net`/`std::thread` outside `crates/app/src/engine.rs`).
- `tools/check.sh --only py`: `py_compile`, `unittest` across `tools/**` and `packaging/tests`, `decky/tests`, `shellcheck`, `tools/docs/check.py`, and `tools/re/fill_map.py --check`.
- `tools/check.sh --only decky`: `pnpm -C decky install --frozen-lockfile`, `pnpm -C decky run typecheck` (plus `api.rs` <-> `types.ts` check in X4b `#439`), and `pnpm -C decky run build`.

### 2. Cross-compiling Windows x64 stereo hook DLLs & helpers on Linux

Inside the Linux build container (`$FLAT3D_BUILD_BOX`):

1. **Fetch the Microsoft CRT & Windows SDK once via `xwin` (licence accepted in ruling 21):**
   ```bash
   tools/build-win.sh --fetch-sdk
   ```
2. **Build Rust Windows binaries (`flat3d-uevr-inject.exe`, `flat3d-aw2-proxy`):**
   ```bash
   tools/build-win.sh --install
   tools/build-win.sh --aw2 --install
   ```
   Links statically against `$XWIN` with `rust-lld`, verifies the `MZ` header, prints SHA-256, and installs into `~/.local/share/flat3d/bin/` (and `bin/aw2/version.dll` for `--aw2`).
3. **Build C++ game hook DLLs (Spider-Man 2 `SM2VR` fork via `tools/build-spidy.sh --install`, Death Stranding 2 Decima hook via `tools/build-win.sh --ds2 --install`, 007 First Light Glacier plugin via `tools/build-win.sh --007 --install`, ACE COMBAT 7 UE 4.18 `IStereoRendering` device via `tools/build-win.sh --ac7 --install`, Control `threshold` DX12 harness via `tools/build-win.sh --control --install`):**
   ```bash
   tools/build-spidy.sh --install
   tools/build-win.sh --ds2 --install
   tools/build-win.sh --007 --install
   tools/build-win.sh --ac7 --install
   tools/build-win.sh --control --install
   ```

### 3. Packaging & installing on SteamOS

Both faces and the engine build from the same tagged commit so data schemas and binaries never drift:

1. **Desktop Mode AppImage (`dist/Dimensions-x86_64.AppImage`):**
   ```bash
   packaging/build-appimage.sh
   ```
   Builds `flat3d-app`, `flat3d-inject`, and `flat3d-run` (`--release --locked`), stages `AppDir/usr/bin/{flat3d-app,flat3d-inject,flat3d-run}` and `AppDir/usr/{recipes,displays,systems}`, verifies zero stray `.so` libraries are bundled, and packs `dist/Dimensions-x86_64.AppImage` with pinned `appimagetool` and `type2-runtime`. Launch in SteamOS Desktop Mode and run Setup -> **Install** (or `flat3d-inject install`) to populate `~/.local/bin/flat3d-run` and `~/.local/share/flat3d/`.
2. **Game Mode Decky Plugin (`dist/flat-to-3d.zip`):**
   ```bash
   packaging/build-decky.sh
   ```
   Builds the Rollup frontend (`decky/dist/index.js`) and release engine binaries (`flat3d-inject`, `flat3d-run`), stages `flat-to-3d/{dist/index.js,package.json,plugin.json,main.py,README.md,LICENSE}` and `flat-to-3d/bin/{flat3d-inject,flat3d-run,recipes/,displays/,systems/}`, and writes `dist/flat-to-3d.zip`. Install in SteamOS Game Mode via **Quick Access Menu (`...`) -> Decky -> Settings -> Developer -> Install Plugin from ZIP** (unpacks into `~/homebrew/plugins/flat-to-3d/`).
3. **Post-install readiness check:**
   ```bash
   ~/.local/bin/flat3d-inject doctor
   ```

## Open-source pieces & provenance

Full peer evaluation lives in [PEERS.md](../PEERS.md). Licences are strictly enforced (rulings 8, 16, 50, 70):
- **[SM2VR](https://github.com/howesjamie5-code/SM2VR)** (GPL-3.0) and **[SpidyVR](https://github.com/IlyaMez/SpidyVR)** (GPL-3.0): upstream stereo-camera base for Marvel's Spider-Man 2 (`#441`, `#442`), forked with OpenXR and head-tracking stripped and paired with **[HEROVR](https://github.com/lecutis7of9/HEROVR)** v0.0.83's zero-RVA `eye_taa.hpp` / `view_gates.hpp` headers (GPL-3.0) and **[threshold](https://github.com/AndrewGaspar/threshold)**'s DX12 `3840x1080` Full-SBS swapchain compositor (MIT).
- **[ZKntSDK](https://github.com/OrfeasZ/ZKntSDK)** (GPL-3.0-or-later) and **[ZHMModSDK](https://github.com/OrfeasZ/ZHMModSDK)** (GPL-3.0): Glacier mod loader and camera structures for 007 First Light (`#291`, `#294`).
- **[odradek](https://github.com/ShadelessFox/odradek)** (GPL-3.0) and **[ds2-arachnophobia-mod](https://github.com/ahvonenj/ds2-arachnophobia-mod)** (GPL-3.0): Decima type and camera hook references for Death Stranding 2 (`#444`, `#445`).
- **Geo-11** and community 3DMigoto shader fixes (fetched at inject time via `packaging/pins`, never vendored) and **[threshold](https://github.com/AndrewGaspar/threshold)** (MIT, wrapped in `games/control/` for `#451` evaluation): stereo routes for Control (`#43`, `#46`, `#451`).
- **[glasses-keeper](https://github.com/Sparky-OS/glasses-keeper)** (GPL-3.0) and **[xreal-deck](https://github.com/btolfa/xreal-deck)** (MIT): EDID and mode-list references for Xreal One Pro detection (`#431`).
- **[Rai Pal](https://github.com/Raicuparta/rai-pal)** (GPL-3.0) and **[Kaon](https://github.com/LorenDB/kaon)** (GPL-3.0): references for Steam library scanning and Proton UEVR profile layout.
- **[iced](https://github.com/iced-rs/iced)** (MIT) and **[Decky Loader](https://github.com/SteamDeckHomebrew/decky-loader)** (with **[PowerTools](https://github.com/NGnius/PowerTools)**, GPL-3.0, as the Rust-binary-plus-thin-TS pattern): host toolkits for the two faces.
- **Ghidra** (Apache-2.0) and **[REA](https://github.com/morluto/rea)** (MIT, ruling 22): binary analysis and reverse-engineering workbench.
