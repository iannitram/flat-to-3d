# Roadmap: six games in true 3D on the Xreal One Pro glasses

Where the project stands and the step-by-step execution plan to 1.0. The spec is [SPEC.md](../SPEC.md), project terminology lives in [GLOSSARY.md](../GLOSSARY.md), peer and upstream provenance is in [PEERS.md](../PEERS.md), and the post-X1 architecture map is [code-map.md](code-map.md).

**1.0 scope (re-planned 2026-12-06, rulings 56-77; `SPEC.md` approved by the owner 2026-12-06; roadmap re-ordered and expanded 2026-12-11):**
- **Display & host:** Xreal One Pro glasses plugged over USB-C into the Strix Halo SteamOS handheld (rulings 1, 2, 56, 57, 60). In 3D mode (Full SBS), the glasses expose one `3840x1080` @ 60 Hz display (`1920x1080` per eye) and split the left half to the left eye and the right half to the right eye in hardware. No background daemon, no root/udev rules, no WiVRn/adb, no separate viewer process, and no SteamVR (rulings 57, 61, 64, 70).
- **Picture bar:** `1920x1080` per eye at **30 or more real frames per second** on the gamepad through Steam Input (M19, ruling 66). Frame generation (such as 2x to fill the glasses' 60 Hz refresh) and upscalers are allowed on top of 30+ real fps; alternate-eye rendering (AER) is never used (ruling 78, superseding 44).
- **Execution priority order:**
  1. **Phase 1 — SteamOS Engine, `iced` Desktop App, and Game Mode Decky Plugin** (`X0` completion after `X1`, then `X2`, `A1`/`X3`, `A2`–`A5`, `X4`, `X5` packaging & installation).
  2. **Phase 2 — Initial Target Games FIRST:** **Marvel's Spider-Man 2** (`steam:2651280`) and **DEATH STRANDING 2: ON THE BEACH** (`steam:3280350`) — both installed on the machine today with initial `build`-status recipes in `recipes/`.
  3. **Phase 3 — Remaining 1.0 Games:** **007 First Light** (`steam:3768760`), **ACE COMBAT 7: SKIES UNKNOWN** (`steam:502500`), **Control** (`steam:870780`), and **Alan Wake 2** (`epic:...` via Epic's SteamOS launcher after `ER` `#450`).
- **Out of 1.0:** Quest 2 and all VR headsets, SteamVR, `flat3d-viewer`, the link service, the laptop one-eye mirror, Heroic (ruling 76), STAR WARS Zero Company (finished, ruling 58), Planet of Lana (`after-1.0`, ruling 43), Forza Horizon 6 (`after-1.0`, ruling 45), Steam Frame (`#12`).

## The 1.0 play round trip

1. **Glasses on.** Plug the Xreal One Pro glasses into USB-C and switch them to **3D mode** (Full SBS) from the glasses' on-screen menu or Quick Button. The display drops for ~1.87 s and reconnects advertising `3840x1080` @ 60 Hz. Nothing runs in the background.
2. **Press Play** on a `3D Ready` game in Steam (Game Mode or Desktop Mode). Steam invokes `flat3d-run %command%`, which reads `/sys/class/drm` directly to confirm the glasses are in `3d` mode and checks `~/.config/flat3d/settings` to confirm the game's 3D switch is `on`, applies the recipe's route idempotently through the change journal, and `exec`s the game (M9, M35).
3. **Play.** The game's stereo hook renders left and right eye views into its own `3840x1080` backbuffer (`0..1920` left eye, `1920..3840` right eye) with HUD and menus pinned at screen depth (~0 px disparity). Screen size, distance, and spatial anchoring are controlled on the glasses themselves; head motion never steers the game camera (ruling 67).
4. **Anything else plays flat.** If the glasses are unplugged, in normal `1920x1080` mode, or the game's 3D switch is `off`, `flat3d-run` ensures any route changes are cleanly undone/bypassed and runs `%command%` flat (M9, M40). Unplugging or toggling 3D mode mid-game never closes a running game; restarting switches cleanly between 3D and flat (M40, ruling 68).

<a id="where-it-stands"></a>

## Where it stands (2026-12-11, post-X1 baseline)

- **X1 deletion (`#428`, `#429`, `#430`) lands first after tag `quest-wivrn-last`:** Every Quest-2, WiVRn, `adb`, `watch` daemon, battery/heat health, PipeWire/OpenXR `crates/viewer`, Vulkan `crates/ui-layer`, `headsets/`, `eye_view.rs`, `play_3d.rs`, `headset_page.rs`, Heroic (`heroic.rs`, `heroic_wrapper.rs`), `third_party/SpidyVR` submodule, and dead first wrapper path (`prepare`/`run`/`exec_spec`) is removed (rulings 61, 64, 73, 76).
- **Desktop Mode hardware facts proven (`X0`, 2026-12-06, [device-log.md](notes/device-log.md)):** On `card0-DP-1`, Xreal One Pro keeps identical EDID identity in both modes (vendor `MRG`, product `0x4100`, monitor name `XREAL One Pro`, 128-byte base block) and differentiates modes strictly by mode timings: normal mode advertises `1920x1080` @ 60/90/120 Hz; Full SBS 3D mode drops connector status to `disconnected` for 1.87 s and reconnects with a single `3840x1080` @ 60.00 Hz mode (297 MHz pixel clock). Left/right eye separation, `-24 / 0 / +24` px disparity ordering, and glasses-native anchor/size/distance all work. KDE applies a `1.25` X11 scale (`4800x1350` logical Xwayland size) in Desktop Mode; Game Mode `gamescope` behavior is the remaining `X0` check (`#427`).
- **Installed games & initial recipes:** Spider-Man 2 (`2651280`), DEATH STRANDING 2: ON THE BEACH (`3280350`), and 007 First Light (`3768760`) are installed on the Strix Halo machine; ACE COMBAT 7 (`502500`) awaits mounting/installing its library drive. Initial `build`-status recipes `recipes/2651280-spider-man-2.recipe` and `recipes/3280350-death-stranding-2.recipe` document baseline 3D/SBS settings and route promotion gates.
- **Completed hook & binary research:** 007 First Light offline check (`F1`, `#290`) and Glacier VR-device map (`FR`, `#288`, [hooks/3768760-007-first-light.md](hooks/3768760-007-first-light.md)); Spider-Man 2 binary identity (`Spider-Man2.exe` v2.810.0.0, build `24651585`, [research note](notes/research/games/2651280-spider-man-2.md)) and initial address table (`games/spiderman2/map.toml`); ACE COMBAT 7 (`AR`, `#286`, [hooks/502500-ace-combat-7.md](hooks/502500-ace-combat-7.md)); Control (`GR`, `#287`, [hooks/870780-control.md](hooks/870780-control.md)); Alan Wake 2 (`WR`, `#289`, [hooks/epic-alan-wake-2.md](hooks/epic-alan-wake-2.md)) and forwarding `version.dll` proxy (`games/alan-wake-2/proxy/`).

## Execution dependency flow

```mermaid
flowchart LR
    X1["X1 (#428-#430): Post-Quest deletion"] --> X2["X2 (#431): glasses.rs + .display"]
    X0["X0 (#427): Game Mode DRM/gamescope check"] --> X2
    X2 --> A1["A1/X3 (#432): Unified launch_decision + flat3d-run"]
    X1 --> A2a["A2a (#433): Exact route key"]
    A1 --> A2b["A2b (#434): Route trait seam"]
    A2a --> A2b
    A2b --> A3["A3 (#435): Change journal"]
    X1 --> A4a["A4a (#436): Split steam/"]
    A4a --> A4b["A4b (#437): Store seam"]
    A1 --> A4b
    A1 --> X4["X4 + A5 (#438-#440): iced app + Decky QAM + table CLI"]
    X4 --> X5["X5 (#315, #129, #134): doctor + AppImage + Decky zip"]
    X1 --> S2["Phase 2A: Spider-Man 2 (S2 #441 -> S3 #442 -> S4 #23 -> S5 #29)"]
    X0 --> S2
    A3 --> S2
    X1 --> DS2["Phase 2B: Death Stranding 2 (D1 #443 -> DR #444 -> D2-D4 -> D6 #448 -> D5 #449)"]
    X0 --> DS2
    A3 --> DS2
    A3 --> P3["Phase 3: 007 (#291-#298), AC7 (#40-#47), Control (#43-#49), AW2 (#450, #293-#303)"]
```

## Phase 1 — Linux (SteamOS) Engine, `iced` Desktop App, and Game Mode Decky Plugin

Phase 1 turns the post-X1 Rust workspace into a stateless, daemon-free stereo launcher, desktop inspector, and Game Mode QAM plugin tailored to the Xreal One Pro glasses.

| Step | Issue(s) | Musts | Summary | Depends on |
|---|---|---|---|---|
| **X1** | `#428`, `#429`, `#430` | — | Tag `quest-wivrn-last`; delete Quest link daemon, viewer, UI layer, headsets, Heroic, dead first wrapper, and tests (rulings 61, 64, 73, 76) | tag on `main` |
| **X0** | `#427` | M34 | Complete Game Mode (`gamescope`) device verification on Xreal One Pro (Desktop Mode done 2026-12-06) | owner device |
| **X2** | `#431` | M35 | Stateless DRM display detection (`glasses.rs`) + `displays/xreal-one-pro.display` (`not-connected`, `normal`, `3d`) | X0, X1 |
| **A1 / X3** | `#432` | M9, M30, M40 | Single `launch_decision.rs` shared by `flat3d-run`, game rows, `inject`, and `3D Ready` collection | X1, X2 |
| **A2** | `#433`, `#434` | M9 | Exact `route` key in recipes (ruling 74) + one `Route` trait seam per route module (ruling 77) | X1, A1 |
| **A3** | `#435` | M40 | Unified atomic change journal replacing `UndoRecord`, `.env` files, `LaunchRecord`, and `ini_patch` records (ruling 75) | A2 |
| **A4** | `#436`, `#437` | M9 | Split `steam.rs` into `steam/` modules + `StoreKey`-native store seam (Steam active; Epic awaits `ER` `#450`) | X1, A1 |
| **X4 + A5** | `#438`, `#439`, `#440` | M11, M24, M30 | Finalize 3-tab `iced` Desktop app, slim Decky QAM panel with generated `types.ts`, and table-driven CLI dispatch | A1, X1 |
| **X5** | `#315`, `#129`, `#134` | M24 | Re-cut `doctor` & `setup fetch` for glasses; build, verify, and install AppImage & Decky `.zip` on SteamOS | X2, X4, A5 |

### Step X1 (`#428` -> `#429` -> `#430`) — Post-Quest codebase cleanup (lands first)

- **What it is for:** Removes ~8,000+ lines of Quest 2, WiVRn, `adb`, systemd link daemon, PipeWire-to-OpenXR viewer, Vulkan UI layer, Heroic, and legacy wrapper code after tagging `quest-wivrn-last`, leaving only the core engine, faces, recipes, packaging, and cross-build tools (rulings 61, 64, 73, 76).
- **Exact modules/files touched:**
  - `#428` (X1a): Deletes `crates/engine/src/{link.rs,link/,watch.rs,watch/,health.rs,setup.rs}`, `crates/engine/src/face/{link_view.rs,link_model.rs,headset_view.rs}`, `crates/app/src/{headset_page.rs,view_headset.rs}`, `packaging/{flat3d-link.service,flat3d-quest.rules,build-tools.sh}`, Quest/WiVRn/adb pins in `packaging/pins`, `wivrn-install` in `systems/`, `sessions/link-smoke.toml`, and CLI subcommands `start-3d`, `stop-3d`, `watch`, `snapshot`, `setup packages`, `setup install-apps`, `setup launch-env`.
  - `#429` (X1b): Deletes `crates/viewer/`, `crates/ui-layer/`, `packaging/VkLayer_FLAT3D_ui.json`, `crates/engine/src/{eye_view.rs,headsets.rs}`, `headsets/`, OpenXR env injection and viewer sidecar spawning in `crates/engine/src/{wrapper.rs,injectors/geo11.rs}`, and `clippy-xr`/`clippy-capture` gates in `tools/check.sh`.
  - `#430` (X1c): Deletes `crates/engine/src/{heroic.rs,heroic_wrapper.rs}`, `crates/app/src/play_3d.rs`, `third_party/SpidyVR`, `.gitmodules`, and the dead first wrapper functions (`prepare`, `run`, `exec_spec`) in `crates/engine/src/wrapper.rs`, plus all unit/integration tests of deleted modules (listed per PR under ruling 73).
- **How to build and test end-to-end:**
  - `git grep -i -E "wivrn|adb|quest|dumpsys"` across `crates/`, `decky/`, `packaging/`, and `systems/` (zero hits outside tag-history comments).
  - `git grep -i -E "openxr|pipewire|flat3d-viewer|XR_RUNTIME"` across `crates/` and `packaging/` (empty).
  - `git grep -i heroic crates/ decky/` (empty).
  - `tools/check.sh` passes fmt, clippy, workspace tests, Python tests (including `tools/session/test_session.py` and `tools/docs/check.py`), and Decky typecheck/build.
- **Done criteria:** Clean post-X1 workspace compiling with temporary "always flat" wrapper fallback until X2 and A1 wire live glasses detection; `docs/code-map.md` matches the post-X1 tree.

### Step X0 (`#427`, `needs-owner-device`) — Xreal One Pro Game Mode check (SPEC M34)

- **What it is for:** Completes hardware characterization of the Xreal One Pro in SteamOS **Game Mode** (`gamescope`), complementing the 2026-12-06 Desktop Mode findings ([device-log.md](notes/device-log.md)), so `displays/xreal-one-pro.display` and `glasses.rs` handle both KDE Wayland and `gamescope` sessions accurately.
- **Exact modules/files touched:**
  - New device session `sessions/x0-glasses.toml` (run via `tools/session/session.py`).
  - Appends Game Mode measurements to `docs/notes/device-log.md` and evidence captures under `docs/notes/evidence/`.
- **How to build and test end-to-end:**
  1. Boot the Strix Halo machine into SteamOS Game Mode with Xreal One Pro connected in normal mode; record `/sys/class/drm/card*-DP-*/{status,edid,modes}` and `gamescope` active output resolution.
  2. Switch the glasses to **3D mode** (Full SBS) via the glasses' menu; record connector drop duration (~1.87 s in Desktop Mode), whether `gamescope` automatically renegotiates `3840x1080` @ 60 Hz without manual display settings or crashing, and whether the KDE `1.25` Xwayland scale trap appears or is absent in Game Mode.
  3. Display `docs/notes/evidence/2026-12-06-glasses/sbs_picture.py` in Game Mode and confirm left-only / right-only isolation plus `-24 / 0 / +24` px disparity depth ordering and glasses-side screen anchor/size/distance controls.
- **Done criteria:** Both Desktop Mode and Game Mode behavior, EDID hex, mode timings, hotplug behavior, and eye-isolation results are recorded in `docs/notes/device-log.md`, satisfying SPEC M34.

### Step X2 (`#431`) — Stateless glasses state & `displays/xreal-one-pro.display` (SPEC M35)

- **What it is for:** Enables the engine to identify `not-connected`, `normal`, and `3d` states directly from Linux DRM sysfs connectors in milliseconds with no daemon and no root privileges (rulings 68, 72). Because the Xreal One Pro keeps vendor `MRG`, product `0x4100`, and monitor name `XREAL One Pro` across modes, state classification matches EDID identity first and then inspects the connector's mode list (`3840x1080` present -> `3d`; `1920x1080` only -> `normal`).
- **Exact modules/files touched:**
  - `displays/README.md` and `displays/xreal-one-pro.display` (`key: value` profile specifying EDID vendor `MRG`, product `0x4100`, monitor name `XREAL One Pro`, normal resolutions/refresh rates, and 3D Full-SBS `3840x1080@60`).
  - `crates/engine/src/glasses.rs` (`DrmReader` trait reading `/sys/class/drm/*/status`, `edid`, and `modes`, EDID 128-byte header/descriptor parser, `.display` profile loader, and `detect_glasses` returning `GlassesState`).
  - `crates/engine/src/api.rs` (`GlassesState` enum: `"not-connected" | "normal" | "3d"`, `StatusReport`), `crates/engine/src/paths.rs` (`display_dirs`), `crates/engine/src/cli/engine.rs` (`flat3d-inject status`), `crates/engine/src/cli/doctor.rs`, `crates/engine/src/install.rs`, `packaging/build-appimage.sh`, and `packaging/build-decky.sh` (shipping `displays/*.display` in `usr/displays` and `bin/displays`).
- **How to build and test end-to-end:**
  - `cargo test --locked -p flat3d-inject` running unit/integration tests feeding the real 2026-12-06 captured EDID hex and mode lists (`docs/notes/evidence/2026-12-06-glasses/`) into a fake `DrmReader` across five cases: `not-connected`, `normal` (`1920x1080`), `3d` (`3840x1080`), unknown external monitor connected alongside or instead of glasses, and unreadable connector sysfs entry.
  - On-device: `flat3d-inject status --json` prints `{"ok":true,"command":"status","data":{"glasses":"3d",...}}` within seconds of toggling 3D mode on the glasses.
- **Done criteria:** `flat3d-inject status --json` reports `"not-connected"`, `"normal"`, or `"3d"` accurately; `displays/` ships in install and packaging scripts; `docs/code-map.md` marks `glasses.rs` and `displays/` as `present`.

### Step A1 / X3 (`#432`) — Unified launch decision & stateless `flat3d-run` wrapper (SPEC M9, M30, M40)

- **What it is for:** Consolidates five drifting 3D-vs-flat checks into a single pure module `launch_decision.rs` and rewires `flat3d-run` to decide at process start from `(GlassesState, switch_on, Option<&Recipe>)` with zero `link.json` snapshot file and zero OpenXR environment variables (rulings 68, 77).
- **Exact modules/files touched:**
  - New `crates/engine/src/launch_decision.rs` (`LaunchDecision::{ThreeD { route }, Flat { reason: FlatReason }}`, canonical human wording and run-log reason codes).
  - `crates/engine/src/wrapper.rs` (`plan` and `prepare_with_route` delegate to `launch_decision::decide`; removes stale snapshot checks; keeps `WINEDLLOVERRIDES` merging and never-fail flat fallback on any pre-exec error).
  - `crates/engine/src/injectors.rs` (`check_injectable` delegates to `launch_decision`), `crates/engine/src/face/rows.rs` (`GameRow.plays_3d` and `flat_reason`), `crates/engine/src/face/collection.rs` (`three_d_ready_appids` takes `&BTreeMap<StoreKey, Recipe>` and `&Settings` so `3D Ready` holds injectable `works-now` games whose 3D switch is `on`, fulfilling SPEC M30!), `crates/engine/src/cli/view.rs`, and `crates/engine/tests/launch_decision.rs`.
- **How to build and test end-to-end:**
  - `cargo test --locked -p flat3d-inject` with an exhaustive decision-table test covering: (1) glasses `not-connected`, (2) glasses `normal`, (3) glasses `3d` + switch `off`, (4) no recipe, (5) recipe `stereo-status` != `works-now` (e.g., `build`), (6) `stereo-safe` != `yes`, (7) missing/unknown route, and (8) glasses `3d` + switch `on` + `works-now` recipe -> `ThreeD`.
  - Verify `wrapper_route.rs`, `rows.rs`, and `collection.rs` integration tests pass against the unified decision.
- **Done criteria:** One function decides 3D vs flat everywhere; turning a game's switch off drops it from `3D Ready` while leaving `flat3d-run %command%` in Steam launch options; `flat3d-run` never reads a snapshot file.

### Step A2 (`#433` A2a, `#434` A2b) — Exact `route` key & per-route trait seam (rulings 74, 77)

- **What it is for:** Eliminates fragile substring matching on `stereo-route` (`route_of`) and replaces 13 scattered `match route` blocks across `recipes.rs`, `injectors.rs`, and `wrapper.rs` with one self-contained `Route` trait implementation per route module, so adding Spider-Man 2 (`sm2vr-sbs`), Death Stranding 2 (`decima`), or 007 First Light (`glacier`) touches one route module plus registry entry.
- **Exact modules/files touched:**
  - `#433` (A2a): `crates/engine/src/recipes.rs` (parses optional `route: <id>`, validates known route ids at load time, keeps `stereo-route` purely descriptive), `crates/engine/src/injectors.rs`, `crates/engine/tests/fixtures/recipe-seeds/*.recipe`, and `recipes/README.md`.
  - `#434` (A2b): Defines `RouteHandler` trait (`id`, `allowed_keys`, `check_settings`, `pins_to_fetch`, `apply`) in `crates/engine/src/injectors.rs`; implements it in `injectors/uevr.rs`, `injectors/geo11.rs`, and `injectors/aw2.rs`; deletes the 1-line stub `crates/engine/src/injectors/port.rs`.
- **How to build and test end-to-end:**
  - `cargo test --locked -p flat3d-inject` verifying: unknown `route: bogus` fails `load_recipes_keyed` naming the file and bad route id; absent `route:` on `build`/`untested` recipes loads cleanly and always decides flat; a unit test registers a dummy route implementation without modifying dispatch logic in `injectors.rs`.
  - `git grep "match .*Route" crates/engine/src/` confirms route lookup occurs in one registry function only.
- **Done criteria:** Every route owns its schema, pin list, and file application behind one trait; `port.rs` stub is gone; `tools/check.sh` passes.

### Step A3 (`#435`) — Unified atomic change journal (SPEC M40, rulings 75, 77)

- **What it is for:** Replaces `UndoRecord` (`flat3d-undo 1`), `flat3d-env 1` sidecar files, `LaunchRecord` JSON files, `ini_patch::PatchRecord`, and three ad-hoc rollback helpers with one atomic per-game change journal. Guarantees that switching to a flat launch or running `flat3d-inject undo <game>` restores created files, replaced backups, created directories (deepest-first when empty), INI keys (`ini_patch.rs`), Registry/config edits, and launch options byte-for-byte without touching user saves (SPEC M40).
- **Exact modules/files touched:**
  - `crates/engine/src/undo.rs` (new journal schema, transactional `JournalBuilder`, `is_applied` fingerprint matching route id + settings + file existence, reverse-order `undo`), `crates/engine/src/ini_patch.rs` (wired as the journal's INI entry handler), `crates/engine/src/injectors.rs` (removes separate `.env` file), `crates/engine/src/launch_options.rs`, `crates/engine/src/install.rs`, `crates/engine/src/epic_user_settings.rs`.
- **How to build and test end-to-end:**
  - `cargo test --locked -p flat3d-inject` applying two distinct routes sequentially to a temporary fake game directory + INI file, asserting idempotent reuse on repeat 3D launch, and asserting `undo` restores the directory tree and INI bytes identically to the pre-3D snapshot.
  - Test flat-launch transition: after a 3D session applies route files/INI settings, launching with `GlassesState::Normal` or `NotConnected` undoes/restores any persistent 3D-only graphics/DLL overrides so flat play never inherits 3D settings (SPEC M40).
- **Done criteria:** Single journal format owns apply detection and rollback across all routes and stores; zero `.env` or old `UndoRecord` files remain.

### Step A4 (`#436` A4a, `#437` A4b) — Modular `steam/` & multi-store seam (rulings 55, 76, 77)

- **What it is for:** Splits the 1,214-line `steam.rs` monolith into focused modules (`#436`) and introduces one `StoreKey`-native installed-game model (`steam:<appid>`, `epic:<app name>`) and `Store` adapter trait (`#437`), removing fake `appid: 0` Steam structs.
- **Exact modules/files touched:**
  - `#436` (A4a): Splits `crates/engine/src/steam.rs` into `crates/engine/src/steam/{mod.rs,library.rs,vdf.rs,localconfig.rs}` (adding `steam::compatdata` so `uevr.rs` and DX12 routes resolve Proton prefixes from one helper; evaluates `#390` VDF reuse).
  - `#437` (A4b): `crates/engine/src/catalog.rs`, `crates/engine/src/recipes.rs` (unifies `find_recipe` and `find_recipe_text_keyed` on `StoreKey`, widens `recipes_repo.rs` to `load_recipes_keyed`), `crates/engine/src/api.rs` (`Game` carries `store_key`), `crates/engine/src/cli/view.rs`, `crates/engine/src/wrapper.rs`. Steam store adapter is complete; Epic store adapter returns `NotBuilt` until `ER` (`#450`) lands.
- **How to build and test end-to-end:**
  - `cargo test --locked -p flat3d-inject` verifying all existing Steam VDF/ACF/localconfig tests pass unedited and a mock second store adapter plugs into `catalog` without touching callers.
  - Verify no file in `crates/engine/src/steam/` exceeds ~400 non-test lines and `git grep -n "epic:" crates/engine/src/` hits only `StoreKey` parsing and the Epic store module.
- **Done criteria:** Clean `steam/` modules and `Store` trait seam in place, ready for Steam games now and Epic's SteamOS launcher after `ER` (`#450`).

### Step X4 + A5 (`#438` X4a, `#439` X4b, `#440` A5) — `iced` Desktop App, Decky QAM Panel, & CLI Table Dispatch (SPEC M11, M24, M30)

- **What it is for:** Shapes both user interfaces around the Xreal One Pro workflow and enforces a single Rust-owned contract (`api.rs`) with zero duplicated UI logic or hand-copied TypeScript interfaces (rulings 62, 77).
- **Exact modules/files touched:**
  - `#440` (A5 — CLI table dispatch): `crates/engine/src/cli.rs` (`COMMANDS` rows carry parser + handler directly; deletes pass-through wrappers and moves `switch`, `setting`, `install`, `uninstall`, `run` out of `cli/system.rs`; moves display wording into `face/`).
  - `#438` (X4a — `iced` Desktop App): `crates/app/src/{lib.rs,main.rs,engine.rs,setup_page.rs,games_page.rs,logs_page.rs,view_setup.rs,view_games.rs,view_logs.rs}` — removes CLI subprocess spawning (`run_cli`, `row_from_json`) so `crates/app` calls `flat3d_inject` library functions directly on its worker thread; displays persistent glasses state banner (`Not connected` / `Connected (normal mode)` / `Connected (3D mode)`), `Setup` (from `doctor`), `Games` (per-game 3D switch, recipe details, 3D/flat reason from `launch_decision`, `Undo`), and `Logs`; reminds user when glasses mode changes mid-game that restarting switches between 3D and flat (M40). Extends `crates/engine/tests/architecture.rs` to scan `crates/app/src/`.
  - `#439` (X4b — Game Mode Decky QAM Panel): `decky/src/{panel.tsx,types.ts,engine.ts,collection.ts,launch.ts,index.tsx}`, `decky/main.py`, `decky/plugin.json` — renders top-to-bottom: glasses state (`not-connected`, `normal`, `3d`), then `3D Ready` games with per-game 3D switches; removes Start/Stop 3D, battery/temp health, Auto 3D, Quest Tether, and toast polling (`toasts.ts`, `toastpoll.ts`); fixes duplicate `--json` in `launch.ts`; generates or snapshots `decky/src/types.ts` directly from `crates/engine/src/api.rs` checked by `tools/check.sh --only decky`.
- **How to build and test end-to-end:**
  - `cargo test --locked --workspace` (including `crates/app/tests/*` and `architecture.rs`).
  - `tools/check.sh --only decky` and `tools/check.sh --only py` verifying TypeScript build, `api.rs` <-> `types.ts` schema parity, and `decky/tests/test_*.py`.
- **Done criteria:** Zero `Command::new` or hardcoded UI prose in `crates/app/`; Decky QAM panel shows only glasses state + `3D Ready` switches and syncs launch options & `3D Ready` collection via `SteamClient`; `tools/check.sh` passes 100%.

### Step X5 (`#315`, `#129`, `#134`) — `doctor`, AppImage, Decky `.zip` Packaging & SteamOS Installation (SPEC M24)

- **What it is for:** Re-cuts `flat3d-inject doctor` for the daemon-free glasses architecture and produces the two distributable artifacts from one tagged commit — `dist/Flat_to_3D-x86_64.AppImage` for Desktop Mode and `dist/flat-to-3d.zip` for Decky Loader in Game Mode — verified and installed on the Strix Halo SteamOS machine.
- **Exact modules/files touched:**
  - `crates/engine/src/cli/doctor.rs` (ordered read-only checks with runnable fixes: `glasses` live connector/mode status, `displays` profile validity, `wrapper` `~/.local/bin/flat3d-run` executable bit, `steam` `libraryfolders.vdf` presence, `pins` no `TBD-at-pin` entries required by `works-now` routes, `injector` `flat3d-uevr-inject.exe` when UEVR routes are active, and `system` profile match + informational known problems).
  - `packaging/lib.sh` (`PAYLOAD_BIN=(flat3d-inject flat3d-run)`, removing viewer/adb/UI-layer payloads), `packaging/build-appimage.sh`, `packaging/build-decky.sh`, `packaging/tests/test_packaging.py`, `.github/workflows/appimage.yml`.
- **How to build, package, and install end-to-end on SteamOS:**
  1. **Run full local & CI gate:**
     ```bash
     tools/check.sh
     ```
  2. **Build Desktop Mode AppImage (`dist/Flat_to_3D-x86_64.AppImage`):**
     ```bash
     packaging/build-appimage.sh
     chmod +x dist/Flat_to_3D-x86_64.AppImage
     ```
     Bundles `usr/bin/{flat3d-app,flat3d-inject,flat3d-run}` and `usr/{recipes,displays,systems}` with zero bundled host `.so` libraries.
  3. **Build Game Mode Decky Plugin ZIP (`dist/flat-to-3d.zip`):**
     ```bash
     packaging/build-decky.sh
     ```
     Stages `flat-to-3d/{dist/index.js,package.json,plugin.json,main.py,LICENSE}` plus `flat-to-3d/bin/{flat3d-inject,flat3d-run,recipes/,displays/,systems/}` and zips cleanly.
  4. **Install on SteamOS (no root required):**
     - Run `./dist/Flat_to_3D-x86_64.AppImage` in Desktop Mode and click **Install** on the Setup tab (or run `flat3d-inject install`), placing `flat3d-inject` and `flat3d-run` in `~/.local/bin/` and data profiles (`recipes/`, `displays/`, `systems/`) in `~/.local/share/flat3d/`.
     - In SteamOS Game Mode, open **QAM (`...`) -> Decky (plug icon) -> Settings -> Developer -> Install Plugin from ZIP** and select `dist/flat-to-3d.zip` (unpacks into `~/homebrew/plugins/flat-to-3d/`, where `main.py` sets `0755` on `bin/flat3d-inject` and `bin/flat3d-run`).
     - Run `flat3d-inject doctor --json` and verify `"ok": true` (exit code `0`).
- **Done criteria:** `flat3d-inject doctor` exits `0` on the configured SteamOS machine; `packaging/tests/test_packaging.py` passes; AppImage opens in Desktop Mode and `flat-to-3d.zip` loads in Game Mode Decky QAM showing live glasses state.

## Phase 2 — Initial Target Games FIRST: Spider-Man 2 & DEATH STRANDING 2

Spider-Man 2 (`steam:2651280`) and DEATH STRANDING 2: ON THE BEACH (`steam:3280350`) are both installed on the Strix Halo machine today and have initial `build`-status recipes in `recipes/`. Their non-device steps (`S2` `#441` and `DR` `#444`) run immediately alongside Phase 1; on-device steps run as soon as `X0` (`#427`) finishes. (Note: `SPEC.md` and ruling 59 list 007 First Light second in the overall 1.0 device queue; here Spider-Man 2 and Death Stranding 2 are prioritized first as our primary active stereo-hook tracks while 007 First Light's completed `FR` map waits in Phase 3.)

### Shared Windows x64 cross-compilation toolchain on Linux (`clang-cl` + `lld-link` + `xwin`)

Every in-process game hook DLL is cross-compiled on Linux inside the build container (`$FLAT3D_BUILD_BOX`) without a Windows build host (ruling 21):
1. **Populate the MSVC CRT & Windows SDK splat once (owner licence accepted in ruling 21):**
   ```bash
   tools/build-win.sh --fetch-sdk
   ```
   Unpacks headers and x64 import libraries (`kernel32.lib`, `d3d12.lib`, `dxgi.lib`, `libcmt.lib`, `libvcruntime.lib`, `libucrt.lib`) into `${FLAT3D_XWIN_DIR:-$HOME/.local/share/flat-to-3d/xwin}`.
2. **C++ hook DLLs (SM2VR fork, Decima hook, Glacier SDK):** Configure with CMake + Ninja using `cmake/clang-cl-xwin.cmake` (`CMAKE_C_COMPILER=clang-cl`, `CMAKE_CXX_COMPILER=clang-cl`, `CMAKE_LINKER=lld-link`, `--target=x86_64-pc-windows-msvc`, `/imsvc` SDK paths). `clang-cl` is mandatory where upstream C++ hooks use MSVC structured exception handling (`__try` / `__except`), which MinGW GCC rejects.
3. **Rust proxy/injector binaries (`flat3d-uevr-inject.exe`, `flat3d-aw2-proxy`, Rust DX12 proxies):** Build via `tools/build-win.sh` (`cargo build --locked --release --target x86_64-pc-windows-msvc` with `-Clinker=rust-lld -Ctarget-feature=+crt-static` and `-Lnative` pointing at `$XWIN`), verifying the `MZ` PE header and SHA-256 checksum.

### Track 2A — Marvel's Spider-Man 2 (`steam:2651280`, Insomniac Engine, DX12)

- **Initial recipe:** `recipes/2651280-spider-man-2.recipe` (`stereo-status: build`, `stereo-api: dx12`, `stereo-mod: https://github.com/howesjamie5-code/SM2VR`).
- **Target binary & initial 3D/SBS settings:**
  - `Spider-Man2.exe` v2.810.0.0 (Steam build `24651585`, SHA-256 `c9b912eff96facb746a705ac8b0b83c29faa7bbe53d984a0c5eb45efd0b738c9`; turn Steam auto-updates off while verifying addresses before pattern scans land).
  - Launch flags: `-nolauncher -noStreamline`.
  - Display & graphics (`HKCU\Software\Insomniac Games\Marvel's Spider-Man 2\Graphics` in Proton prefix): borderless windowed `3840x1080` (exclusive fullscreen disables stereo), ray tracing **Off** for eye passes, VSync **Off**, FSR upscaling **On**, frame generation **Off** during `>= 30` real fps verification (optional 2x on top afterward, ruling 66).
- **Exact stereo hook architecture (`SM2VR` fork -> `3840x1080` Full SBS):**
  1. **Base:** Fork `howesjamie5-code/SM2VR` (GPL-3.0 port of `IlyaMez/SpidyVR` targeting `Spider-Man2.exe` v2.810.0.0) under `games/spiderman2/`. Cross-check every RVA against `games/spiderman2/map.toml` and [spiderman2/address-map.md](spiderman2/address-map.md) (`[sm2-clean-eyes.md](notes/sm2-clean-eyes.md)` for per-eye TAA/FXAA/CAS and RT suppression).
  2. **Strip VR runtime & head tracking (rulings 67, 69, 70):** Delete `OpenXR-SDK` linkage, `xrCreateSession`/`xrEndFrame` swapchains, VR controller input, and HMD pose rotation overrides. Lock virtual eye orientation to the game's native controller-driven camera (`Camera2::Camera`) with symmetric horizontal IPD offset (`±0.5 * ipd` along camera right vector) and asymmetric frustum convergence fixed at 2.5 m screen distance.
  3. **Early injection & render ring (< 3 s):** Load at process startup via proxy DLL (`WINEDLLOVERRIDES`) rather than menu-time attach so the 512 MB render memory ring is enlarged within 3 seconds of `Spider-Man2.exe` startup (required to prevent allocator exhaustion across main + left + right eye jobs). Include the Steam ticket guard fix so returning to the main menu under Proton does not exit.
  4. **Same-frame dual-eye render & DX12 Full-SBS composite:** Tag left and right off-screen eye render jobs with the engine frame counter, keeping independent per-eye TAA history and shared exposure/adapted luminance. Before `IDXGISwapChain3::Present` on the `3840x1080` backbuffer, record a D3D12 command list barrier transitioning left/right eye color targets to `D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE` (or `COPY_SOURCE`) and composite/blit the left eye (`1920x1080`) into viewport `[0, 0, 1920, 1080]` and the right eye (`1920x1080`) into viewport `[1920, 0, 1920, 1080]`.
  5. **HUD at screen depth:** Composite Coherent Gameface (`cohtml.WindowsDesktop.dll`) UI and pause/cutscene overlays identically onto both eye halves at `0` horizontal pixel offset (`+1920` px shift into the right half) so text sits cleanly on the screen plane.

| Step | Issue | Must | What, Files, Build/Test & Done Criteria |
|---|---|---|---|
| **S1** | `#7` | M2 | **Offline check (`needs-owner-device`).** *Files:* `sessions/sm2-offline.toml`, [2651280-spider-man-2.md](notes/research/games/2651280-spider-man-2.md). *Test:* `python3 tools/session/session.py run sessions/sm2-offline.toml` with network disabled. *Done:* `Spider-Man2.exe` launches and plays free-roam offline without PSN sign-in (completed November 2026). |
| **S2** | `#441` | M7 | **Fork SM2VR, strip OpenXR/head-tracking, load under Proton.** *Files:* `games/spiderman2/`, `cmake/clang-cl-xwin.cmake`, `tools/build-win.sh`, `packaging/pins`, `games/spiderman2/map.toml`, [spiderman2/plan.md](spiderman2/plan.md), [PEERS.md](../PEERS.md). *Build & test:* Cross-compile DLL with `clang-cl` + `lld-link` + `xwin`; verify `llvm-readobj --coff-imports` lists zero `openxr_loader` imports; launch SM2 under Proton with `WINEDLLOVERRIDES`. *Done:* Game runs under Proton without crashing and frame log confirms both left and right eye passes execute every frame. (If SM2VR's stereo core fails under Proton, document why and activate fallback `#18`–`#21`, `#23`, `#283`.) |
| **S3** | `#442` | M7 | **Full SBS `3840x1080` in-frame output on the glasses (`needs-owner-device`, needs `#427`).** *Files:* `games/spiderman2/` D3D12 SBS compositor, new `sessions/sm2-sbs.toml`. *Build & test:* Build DLL, set Xreal One Pro to 3D mode (`3840x1080` @ 60 Hz), launch SM2, capture frames and frametime CSV, run `python3 tools/stereo/fps.py --min 30` and `python3 tools/stereo/disparity.py`. *Done:* City swinging on gamepad at `1920x1080` per eye and `>= 30` real fps; distant buildings show positive stereo disparity across halves and Coherent Gameface HUD measures ~0 px disparity. |
| **S4** | `#23` | M8 | **Full play session, memory ring & byte-pattern scans (`needs-owner-device`).** *Files:* `games/spiderman2/` (replace remaining fixed RVAs with startup byte-pattern scans from `tools/xmatch/`, verify early `<3 s` render memory ring enlargement and pause/cutscene clock gate), `sessions/sm2-session.toml`. *Test:* Full session on glasses covering city swinging, combat, a Bink/in-engine cutscene, pause menu, and main-menu return. *Done:* Zero dropped eyes, zero eye-pair desync (watch `#389` pause-resume watchdog), and zero crashes across the session. |
| **S5** | `#29` | M12 | **Engine route module & `works-now` recipe.** *Files:* `crates/engine/src/injectors/sm2vr.rs` (behind A2 route seam + A3 change journal for proxy DLL & graphics settings backup/restore), `recipes/2651280-spider-man-2.recipe` (`route: sm2vr-sbs`, `stereo-status: works-now`), `crates/engine/tests/spider_man_2_recipe.rs`. *Test:* `tools/check.sh` + fake-folder apply/undo test + on-device Steam Play launch in 3D mode and normal mode (M9, M40). *Done:* `flat3d-inject list` shows `works-now`; Decky places Spider-Man 2 in `3D Ready` with `flat3d-run %command%`. |
| **Fallback** | `#18`–`#21`, `#23`, `#283` | — | **Clean-room SpidyVR port ([spiderman2/plan.md](spiderman2/plan.md) Steps 2–7 + Step 2r `#283`).** Stays open and unscheduled unless S2 proves SM2VR's stereo core cannot run under Proton. |

### Track 2B — DEATH STRANDING 2: ON THE BEACH (`steam:3280350`, Decima Engine, DX12)

- **Initial recipe:** `recipes/3280350-death-stranding-2.recipe` (`stereo-status: build`, `stereo-engine: decima`, `stereo-api: dx12`, `stereo-mod: none`).
- **Initial 3D/SBS settings:**
  - Display in Xreal One Pro 3D mode (`3840x1080` @ 60 Hz, `1920x1080` per eye); game in borderless windowed `3840x1080`.
  - Graphics baseline: FSR / dynamic upscaling **On**, VSync **Off**, motion blur **Off**, chromatic aberration **Off**, depth-of-field reduced/off if monocular artifacts appear.
  - Stereo rendering mode rule (rulings 66, 71, 78): **two real views per frame only**, at `>= 30` real fps at `1920x1080` per eye on Strix Halo. Alternate-eye rendering is never used (ruling 78, superseding 44); if doubling Decima's passes misses the bar, the work is to make the two-view route faster, not to fall back.
- **Exact stereo hook architecture (Decima camera shift + HUD pinning + Full SBS):**
  1. **Offline & binary reconnaissance (`D1` `#443` + `DR` `#444`, rulings 7, 52):** Confirm network-off play and record PlayStation PC SDK (`PsPcSdk*`) / overlay DLL behavior and exact executable SHA-256 (`tools/re/exe_id.py`). Run headless Ghidra (`tools/ghidra/headless.sh` under `$FLAT3D_HEAVY_LOCK`), RTTI/vtable walks (`tools/research/`), and RenderDoc frame-constant inspection (`tools/rd-trigger/`), using `ShadelessFox/odradek` (Decima RTTI types) and `ahvonenj/ds2-arachnophobia-mod` (`.asi` hook entry & camera-distance structures) strictly as verification checklists (ruling 52). Document verified RVAs and unique `.text` byte patterns (`count == 1`) in `docs/hooks/3280350-death-stranding-2.md`.
  2. **Decima camera & view-projection shift (`D2` `#445`):** Build a self-contained Windows x64 proxy DLL (`dxgi.dll` or `winmm.dll` / `.asi` loader) under `games/death-stranding-2/` with `clang-cl` + `lld-link` + `xwin` using `minhook` and runtime `.text` byte-pattern scans (zero hardcoded RVAs). Hook Decima's camera update / per-view constant-buffer writer: translate the world-space camera origin by `±0.5 * ipd * camera_right` and add horizontal frustum shear `∓(0.5 * ipd * near) / (convergence * right_extent)` to element `proj[2][0]` (column-major) so objects at `convergence` sit at zero disparity on the screen plane.
  3. **Per-eye temporal history & DX12 `3840x1080` Full SBS (`D3` `#446`):** Decima's TAA and upscalers compute motion vectors from `currentViewProj` and `prevViewProj`. Maintain two separate `prevViewProj` / jitter state slots (`eye = 0` Left, `eye = 1` Right) so camera alternation or dual-pass rendering never feeds left-to-right stereo parallax into motion vectors (preventing ghosting/smearing). Capture or redirect each eye's `1920x1080` post-tonemap render target into a persistent D3D12 stereo texture pair and pack Left -> `[0..1920, 0..1080]` and Right -> `[1920..3840, 0..1080]` of the `3840x1080` swapchain backbuffer in a D3D12 command list hook right before `IDXGISwapChain3::Present` (below any Streamline/FSR wrapper).
  4. **HUD, menus & video at screen depth (`D4` `#447`):** Hook Decima's UI/HUD render-pass boundary (after 3D world post-processing, before 2D UI/Bink video composition): either render the 2D UI pass into an unshifted `1920x1080` RGBA target and alpha-blend it identically over both `[0..1920]` and `[1920..3840]` halves, or unshift view/scissor state during UI draw calls so cargo labels, compass markers, menus, and pre-rendered cutscenes measure ~0 px disparity.

| Step | Issue | Must | What, Files, Build/Test & Done Criteria |
|---|---|---|---|
| **D1** | `#443` | M36 | **Offline check, API & PlayStation overlay (`needs-owner-device`).** *Files:* new `docs/notes/research/games/3280350-death-stranding-2.md`, `sessions/ds2-d1-offline.toml`. *Test:* Disconnect network on Strix Halo, launch DS2 from Steam, play into open-world traversal, inspect loaded modules/logs for Direct3D 12 (`vkd3d-proton`), PlayStation PC SDK DLLs, DRM, or anti-cheat. *Done:* Research note records network-off result, exe name/SHA-256/build id, DX12 confirmation, and safety clearance under ruling 7. |
| **DR** | `#444` | — | **Hook-point research on the installed binary (ruling 52).** *Files:* new `docs/hooks/3280350-death-stranding-2.md` (same schema as [hooks/3768760-007-first-light.md](hooks/3768760-007-first-light.md)). *Build & test:* Run `tools/re/exe_id.py`, `tools/ghidra/headless.sh`, masked `.text` byte-pattern uniqueness checks, and `tools/rd-trigger/` constant-buffer capture. *Done:* Every required hook (camera/view matrix writer, projection matrix, `prevViewProj` motion-vector input, DXGI `Present`, and HUD pass boundary) is `verified` with unique byte pattern (`1` match in `.text`), plus a preliminary GPU budget assessment for two real views (AER is retired, ruling 78). |
| **D2** | `#445` | M37 | **One-eye lateral camera shift (`needs-owner-device`).** *Files:* `games/death-stranding-2/` (CMake/Rust proxy DLL + pattern scanner), `tools/build-win.sh`, `sessions/ds2-d2-shift.toml`. *Build & test:* Cross-compile proxy DLL (`clang-cl` + `xwin`), load under Proton via `WINEDLLOVERRIDES`, press debug hotkey to toggle `-IPD / 0 / +IPD` lateral shift. *Done:* Live world camera shifts cleanly left and right on command without crashing, using pattern scans only (zero fixed RVAs). |
| **D3** | `#446` | M37 | **Two views Full SBS (never AER, ruling 78) in `3840x1080` frame (`needs-owner-device`).** *Files:* `games/death-stranding-2/` (per-eye `prevViewProj` state + D3D12 `3840x1080` left/right backbuffer compositor), `sessions/ds2-d3-sbs.toml`. *Build & test:* Run at `3840x1080`, measure frametimes with `tools/stereo/fps.py` and stereo separation with `tools/stereo/disparity.py`. *Done:* Distant terrain shows clear horizontal disparity across halves without TAA ghosting; frame rate meets ruling 66 (`>= 30` real fps with two real views; no AER, ruling 78). |
| **D4** | `#447` | M37 | **HUD, menus & video pinned at screen depth (`needs-owner-device`).** *Files:* `games/death-stranding-2/` (UI/Bink pass isolation & dual-half screen-plane composite), `sessions/ds2-d4-hud.toml`. *Build & test:* Capture gameplay HUD, map/cargo menu, and video cutscene; run `tools/stereo/disparity.py` on UI regions. *Done:* HUD text and menus sit at ~0 px disparity and read comfortably in the glasses. |
| **D6** | `#448` | M38 | **`decima` engine route & change-journal wiring.** *Files:* `crates/engine/src/injectors/decima.rs` (implements A2 `RouteHandler` and A3 change journal for proxy DLL + `3840x1080` config backup/restore), `recipes/3280350-death-stranding-2.recipe` (adds `route: decima`, stays `build` until D5 passes), `packaging/`. *Build & test:* `tools/check.sh` + fake-game-folder apply/undo integration test. *Done:* `flat3d-inject list` and `ensure_applied`/`undo` handle `steam:3280350` cleanly and restore flat settings byte-for-byte. |
| **D5** | `#449` | M38 | **Full session in the glasses & `works-now` promotion (`needs-owner-device`).** *Files:* `sessions/ds2-d5-session.toml`, `recipes/3280350-death-stranding-2.recipe` (`stereo-status: works-now`), `crates/engine/tests/`. *Test:* Play a full delivery, combat encounter, cutscene, and pause cycle on the gamepad in Xreal One Pro 3D mode; then test flat fallback in normal mode (M40). *Done:* Session passes at ruling 66 bar with zero crashes or dropped eyes; recipe promoted to `works-now`. |

## Phase 3 — Remaining 1.0 Games

Once Phase 1's seams (`A1`–`A5`) and Phase 2's DX12 Full-SBS compositor pattern are proven, the remaining four 1.0 games follow their per-engine tracks.

### Track 3A — 007 First Light (`steam:3768760`, Glacier Engine, DX12, SPEC M31)

- **Baseline already complete:** Installed on the Strix Halo machine. `F1` (`#290`) confirmed offline play under an outbound-blocking shim ([research note](notes/research/games/3768760-007-first-light.md)). `FR` (`#288`) verified 17 hook rows in [hooks/3768760-007-first-light.md](hooks/3768760-007-first-light.md): `ZRenderVRDeviceDummy` vtable (`0x2dce588`), `Activate` (slot 44, `0xed9c60`), `SetMode` (slot 12, `0xed8920`), mode field `+0x298` (defaults to `1 = stereo3d`), IPD `+0x10` (`0.064 m`), HMD-present gate byte `+0x780` (must be set to `1` before calling `Activate`), active byte `+0x2ae`, and render-device pointer `+0x17cc0`.
- **Steps to `works-now`:**
  1. **F2 (`#291`, `needs-owner-device`):** Cross-compile `OrfeasZ/ZKntSDK` (GPL-3.0-or-later) from source with `clang-cl` + `xwin` into `dinput8.dll` under `games/007-first-light/`, load under Proton, and confirm SDK initialization log.
  2. **F3 (`#294`, `needs-owner-device`):** Write probe plugin using `FR`'s verified byte patterns: read `[render_device + 0x17cc0]`, set `byte [dummy + 0x780] = 1`, invoke slot 12 (`SetMode(stereo3d)`) and slot 44 (`Activate`), and log view count (`+0x1e0`) and `SRenderCameraData` (`0xd19580`) invocations. (If dormant `stereo3d` no longer renders two views, pivot to fallback `#11`: a two-pass DX12 camera hook on `0xd19580`; never AER, ruling 78.)
  3. **F4 (`#295`, `needs-owner-device`):** Wrap `CreateDXGIFactory*` swapchain `Present` and composite the two `1920x1080` eye surfaces side by side into the game's `3840x1080` DX12 backbuffer.
  4. **F5 (`#296`, `needs-owner-device`):** Keep game input/aiming flat and lock virtual HMD pose to identity so head motion never steers Bond's camera (ruling 67).
  5. **F6 (`#297`, `needs-owner-device`) & F7 (`#298`):** Play a full mission section on Xreal One Pro glasses on gamepad at `>= 30` real fps (`sessions/`), wire `crates/engine/src/injectors/glacier.rs` behind A2/A3, and commit `recipes/3768760-007-first-light.recipe` at `stereo-status: works-now` (SPEC M31).

### Track 3B — ACE COMBAT 7: SKIES UNKNOWN (`steam:502500`, Unreal Engine 4, DX11, SPEC M20)

- **Baseline already complete:** Static hook map `AR` (`#286`) is checked in at [hooks/502500-ace-combat-7.md](hooks/502500-ace-combat-7.md) (UE4 `FFakeStereoRenderingDevice` view-offset/projection functions and `Nimbus` camera classes). Note: `praydog/UEVR` and `oneup03/UU3D` are non-open licences (`learn only` in [PEERS.md](../PEERS.md)), and SteamVR is barred (ruling 70).
- **Steps to `works-now`:**
  1. **AC7-A1 (`#40`, `needs-owner-device`):** Mount/install `502500` on the Strix Halo machine and run `sessions/a1-install.toml` to confirm offline Proton DX11 play.
  2. **AC7-A2 (`#41`, `needs-owner-device`):** Route verification without SteamVR: test UE4's built-in stereo emulation (`-emulatestereo` / `r.EnableStereoEmulation=1` at `3840x1080` Full SBS, tuning eye offset/FOV via `AR`'s verified `FFakeStereoRenderingDevice` hooks and disabling decoupled cockpit pitch, plus cloud-shader stereo fix if needed).
  3. **AC7-A3 (`#42`, `needs-owner-device`) & AC7-A4 (`#47`):** Complete a full combat sortie in the Xreal One Pro glasses on gamepad at `>= 30` real fps (`sessions/a3-sortie.toml`), add the route module behind A2/A3, and land `recipes/502500-ace-combat-7.recipe` at `stereo-status: works-now` (SPEC M20).

### Track 3C — Control (`steam:870780`, Northlight Engine, DX11 Geo-11 or DX12 `threshold`, SPEC M21, M22)

- **Baseline already complete:** Hook map `GR` (`#287`) is checked in at [hooks/870780-control.md](hooks/870780-control.md). Under ruling 64, `G2` (`#44`, viewer) is closed: Geo-11's `sbs` output fills `3840x1080` directly when the game runs at `3840x1080`.
- **Steps to `works-now`:**
  1. **Peer evaluation (`#451`, optional upgrade check):** Evaluate `AndrewGaspar/threshold` (MIT, DX12 same-frame `3840x1080` Full SBS under Proton with per-eye DLSS/TAA/RT history) against DX11 Geo-11 in [870780-control.md](notes/research/games/870780-control.md); switching away from Geo-11 requires an explicit owner ruling amending SPEC M21/M22.
  2. **G1 (`#43`, `needs-owner-device`):** Pin `geo11` and `control-fix` checksums via `packaging/pin.sh`, apply `injectors/geo11.rs` to `Control_DX11.exe` configured for `3840x1080` Full SBS (`gl_sbs`), and run `sessions/g1-geo11.toml` verifying stereo depth directly on the `3840x1080` glasses display with no viewer (SPEC M21).
  3. **G4 (`#46`, `needs-owner-device`) & G4b (`#49`):** Play a full mission section on gamepad in Xreal One Pro 3D mode at `>= 30` real fps (`sessions/g4-control.toml`) and promote `recipes/870780-control.recipe` to `stereo-status: works-now` (SPEC M22).

### Track 3D — Alan Wake 2 (`epic:...`, Northlight Engine, DX12 via Epic's SteamOS Launcher, SPEC M32)

- **Baseline already complete:** Heroic is retired (ruling 76). Static hook map `WR` (`#289`) is checked in at [hooks/epic-alan-wake-2.md](hooks/epic-alan-wake-2.md) (`rend::View` setters, `renderWorldInternal`, DXGI `Present` below Streamline), and the forwarding `version.dll` proxy crate compiles at `games/alan-wake-2/proxy/`. *(Ruling 78 retires the AER route below: Alan Wake 2 needs a two-real-views route, still to be found.)* Earlier plan, superseded: because Northlight's GPU budget on integrated graphics precludes doubling the full world pass, ruling 44 authorized alternate-eye rendering at 30+ real frames per eye (now retired, ruling 78).
- **Steps to `works-now`:**
  1. **ER (`#450`, `needs-owner-device`) & Epic Store Adapter (`A4b` `#437`, `#386`, `#387`):** Inspect Epic's official SteamOS launcher on the Strix Halo machine and record findings in `docs/notes/research/epic-steamos-launcher.md` (marking [aw2-heroic-launch.md](notes/aw2-heroic-launch.md) and [epic-alan-wake-2-heroic-files.md](notes/research/games/epic-alan-wake-2-heroic-files.md) historical): where installed manifests live, which Proton prefix AW2 runs in, how per-game launch wrappers/env variables attach, and whether `crates/engine/src/epic_user_settings.rs` applies or is replaced. Implement the Epic side of A4's `Store` trait.
  2. **W2 (`#293`, `needs-owner-device`):** Verify launching AW2 from Epic's SteamOS launcher in Game Mode and confirm `games/alan-wake-2/proxy` (`version.dll`) loads and logs cleanly.
  3. **W3 (`#299`, `needs-owner-device`):** Hook `rend::View` camera/frustum setters in `games/alan-wake-2/proxy` using `WR`'s verified byte patterns and prove live lateral camera shift on hotkey.
  4. **W4 (`#300`, `needs-owner-device`):** *(Retired by ruling 78: needs a two-real-views route instead.)* Implement AER left/right frame alternation with separate per-eye previous-view matrices (preventing FSR/DLSS/TAA ghosting) and composite the latest left/right eye pair into the `3840x1080` DX12 backbuffer.
  5. **W5 (`#301`, `needs-owner-device`):** Pin HUD, Mind Place UI, and live-action video overlays flat at screen depth (~0 px disparity).
  6. **W6 (`#302`) & W7 (`#303`, `needs-owner-device`):** Wire `crates/engine/src/injectors/aw2.rs` (`renderer.ini` patch + `version.dll` copy) through A2's route seam and A3's change journal; play a full chapter section in Xreal One Pro 3D mode at `>= 30` real fps *per eye* and land `recipes/epic-alan-wake-2.recipe` (`store-key: epic:...`, `stereo-status: works-now`, SPEC M32).

<a id="hook-point-research-ruling-52"></a>

## Hook-point research standard (ruling 52)

Every game track that hooks a binary executes a static/capture hook-point research step on the installed game before writing hook code against it (rulings 51, 52). Peer addresses (`SM2VR`, `HEROVR`, `ZKntSDK`, `odradek`, `ds2-arachnophobia-mod`, `threshold`, `torchbearer`) are verification checklists only, never copied blindly.

Each map in `docs/hooks/` or `docs/spiderman2/` records:
1. Executable file name, byte size, SHA-256, PE file version, and Steam build id (or Epic build version).
2. One row per hook: item & consuming step, RVA / struct offset, a unique masked `.text` byte pattern (`1` match across `.text`), discovery provenance (tool, method, date: RTTI walk, string xref, Ghidra Version Tracking, `tools/xmatch/`, or `tools/rd-trigger/` RenderDoc capture), status (`verified` or `lead`), and peer checklist (`agrees` or `differs`). Runtime code uses `verified` rows only.

| Game | Research Step | Map Path | Status |
|---|---|---|---|
| Marvel's Spider-Man 2 | `games/spiderman2/map.toml` + S2 (`#441`) / fallback Step 2r (`#283`) | [spiderman2/address-map.md](spiderman2/address-map.md) | Baseline map in repo; S2 verifies SM2VR hooks against build `24651585` |
| DEATH STRANDING 2 | `DR` (`#444`) | `docs/hooks/3280350-death-stranding-2.md` | Ready to run after `D1` (`#443`) |
| 007 First Light | `FR` (`#288`) | [hooks/3768760-007-first-light.md](hooks/3768760-007-first-light.md) | **Done** (17 `verified` rows, 1 DXGI `lead`) |
| ACE COMBAT 7 | `AR` (`#286`) | [hooks/502500-ace-combat-7.md](hooks/502500-ace-combat-7.md) | **Done** (static UE4 + `Nimbus` map) |
| Control | `GR` (`#287`) | [hooks/870780-control.md](hooks/870780-control.md) | **Done** (D3D11 entry & shader hashes) |
| Alan Wake 2 | `WR` (`#289`) | [hooks/epic-alan-wake-2.md](hooks/epic-alan-wake-2.md) | **Done** (`rend::View` & `renderWorldInternal` map; RenderDoc constant capture optional) |

## Immediate execution queue (what runs right now)

1. **Land X1 (`#428` -> `#429` -> `#430`)** on `main` after tag `quest-wivrn-last`, and complete **X0 (`#427`)** in SteamOS Game Mode on the Strix Halo device.
2. **Parallel host engineering (no device blocking):** Once X1 lands, run **X2 (`#431`)**, **A2a (`#433`)**, **A4a (`#436`)**, and **A5 (`#440`)** in parallel, followed immediately by **A1/X3 (`#432`)** -> **A2b (`#434`)** -> **A3 (`#435`)**, **A4b (`#437`)**, **X4 (`#438`, `#439`)**, and **X5 (`#315`, `#129`, `#134`)**.
3. **Parallel Phase 2 game engineering:** Start **Spider-Man 2 `S2` (`#441`)** (SM2VR fork build & Proton load) and **Death Stranding 2 `D1` (`#443`) + `DR` (`#444`)** immediately, plus **Epic SteamOS launcher research `ER` (`#450`)** in the background for Phase 3.

## Post-1.0 Roadmap

Features deferred until after the 1.0 six-game milestone:

- **SBS-friendly 2D desktop mirror + `3D` menu-bar indicator (`#510`, `after-1.0`):** Keep the Xreal One Pro glasses in `3840x1080` Full-SBS 3D mode (avoiding hardware mode-switch disconnects), while presenting a comfortable fused 2D desktop in the glasses (mirroring a `1920x1080` desktop into both eye halves when no 3D game is fullscreen) instead of cross-eyed split-screen, plus a menu-bar indicator image that reads flat in 2D / superwide modes and pops into 3D via horizontal disparity when in SBS 3D mode.
  - **Step 1 (`#510`):** Research Xreal community peers and Linux Wayland / KDE Plasma 6 / `gamescope` / PipeWire options.
- **Xreal One Pro host control (`#512`, `after-1.0`):** Use the imported `169.254.2.1:52999` USB/TCP client (`third_party/xreal/xreal_one_protocol.py` from `btolfa/xreal-deck`) in the app and automated test harness for keep-awake (`SET_WEAR_DETECTION`, `SET_SLEEP_LEVEL`), display/spatial settings, and (pending peer verification) 2D/3D Full-SBS mode switching alongside the Xreal Eye camera without the Android/Unity Xreal SDK.
- **Additional `after-1.0` backlog:** Planet of Lana (`#45`, `#48`), Forza Horizon 6 (ruling 45), generic DX12 stereo outside the six (`#11`, unless needed as 007 First Light's fallback), Steam Frame OpenXR compatibility (`#12`), Uncharted 3 (`#13`), convergence/pop-out controls (`#4`), big-bucket survey (`#8`), and additional game stores (`#357`–`#359`).

## Archive: Quest 2 & Zero Company history (to 2026-11-18)

Prior Quest 2 / WiVRn / `flat3d-viewer` work is preserved in git at tag `quest-wivrn-last` (ruling 61) and in `docs/plans/roadmap-v2/progress.md` (Waves 0–6, `WP-00`..`WP-38`). Where any historical note below differs from Phases 1–3 above, Phases 1–3 above govern.

<a id="today-2026-11-18-zero-company-in-3d-and-what-that-changes"></a>

- **2026-11-18 milestone (STAR WARS Zero Company, `2075800`):** Proved Unreal 5.6.1 built-in stereo emulation (`r.EnableStereoEmulation`) at steady 60 fps from ~30 real frames with `lsfg-vk` 2x frame generation; the owner subsequently finished the game, so Zero Company retired from 1.0 Musts on 2026-12-06 (ruling 58), while its UE stereo-emulation finding informs ACE COMBAT 7 (`#41`) and its "never close a running game; restore pre-3D settings on flat launch" rule became SPEC M40.
- **After-1.0 backlog (`after-1.0` label):** Planet of Lana (`#45`, `#48`), Forza Horizon 6 (ruling 45), generic DX12 stereo outside the six (`#11`, unless needed as 007 First Light's fallback), Steam Frame OpenXR compatibility (`#12`), Uncharted 3 (`#13`), convergence/pop-out controls (`#4`), big-bucket survey (`#8`), and additional game stores (`#357`–`#359`).
