# Spec

**1.0 means:** I put on the Xreal One Pro glasses, plugged into the Z13 and set to 3D mode, and press **Play** on one of six games in Steam (Game Mode or Desktop Mode): Marvel's Spider-Man 2, 007 First Light, DEATH STRANDING 2: ON THE BEACH, ACE COMBAT 7, Control or Alan Wake 2. The game plays in true stereo, both eyes side by side at 1920x1080 per eye, gamepad in hand, at 30 or more real frames per second. With the glasses unplugged or in their normal mode, the same Play button plays it flat. A Decky panel and a small native Rust desktop app (iced) show the glasses' state and a 3D switch per game. Order (ruling 59): Spider-Man 2, 007 First Light, Death Stranding 2, then ACE COMBAT 7, Control, Alan Wake 2. True stereo means two real views drawn in the same frame; alternate-eye rendering is never used (ruling 78, superseding 44). The words are in [`GLOSSARY.md`](GLOSSARY.md).

**Approved by the owner:** 2026-12-16, the owner: Desktop Mode companion app expansion for M24 (four pages — Setup, Glasses, Games, Logs — SteamOS-native dark design system, SBS-friendly 2D view mode, keyboard and gamepad navigation, stereo presets, Xreal One Pro host controls where supported, and optional in-app tray indicator and desktop notifications with no background service). Earlier on 2026-12-16, the owner, the question tool: "Approve (Recommended)" for M41 and the M11 and M24 edits, and "Yes, add them (Recommended)" for Animal Crossing: New Horizons and Mafia: The Old Country in the faces' game list (ruling 79). Before that: 2026-12-06, the owner, the question tool: "Re-approve SPEC (Recommended)" for the spec as re-planned that day (rulings 56-72 in `docs/notes/DECISIONS.md`: the glasses replace the Quest 2, the games list changed, and the link service, the viewer and the headset pages left 1.0), then "Yes, approved with the edits (Recommended)" for the edits to rulings 69-70 and M7 and M20 that take SteamVR out, then "Yes, approve that edit (Recommended)" for M32's move from Heroic to Epic's SteamOS launcher (ruling 76). Earlier approvals (2026-11-11, rulings 43-47; 2026-11-12, ruling 42) covered the Quest 2 spec and are history.

A Must or a Won't changed after approval sends the line above back to "not yet".

## Musts

Almost every check needs the owner's Z13, the games and the glasses, so those checks are marked `needs-owner-device`. The engine's logic tests run in CI. Musts keep their numbers; retired ones are listed [below](#retired).

| # | Must | Done looks like | Check |
|---|---|---|---|
| M34 | WHEN the glasses are plugged into the Z13 and set to 3D mode, SteamOS SHALL show them as one 3840x1080 display in Game Mode and in Desktop Mode, and a side-by-side test picture SHALL reach the correct eyes (rulings 56, 57). | The left half is seen only by the left eye and the right half only by the right. The mode's refresh rate, and whether the glasses' anchored screen works in 3D mode, are written into the glasses' profile under `displays/`. | on the device (`needs-owner-device`) |
| M35 | THE ENGINE SHALL tell three states of the glasses from the connected displays, with no background service and no root: not connected, connected in normal mode, connected in 3D mode (ruling 68). | `flat3d-inject status` names the state; switching the mode on the glasses changes it within a few seconds. | engine unit tests on sample connector data; on the device (`needs-owner-device`) |
| M9 | THE ENGINE SHALL list the installed games with their stereo status from the recipes (recipes are store-keyed: `steam:<appid>`, `epic:<app name>`, rulings 55, 76), and the launch wrapper `flat3d-run %command%` SHALL, when the glasses are in 3D mode and the game's 3D switch is on, apply the recipe's route for that game and then run the game; otherwise it SHALL run the game unchanged (flat) (rulings 26, 27, 68). | `flat3d-inject list` shows a works-now game as `works-now`; launching it from Steam with the glasses in 3D mode plays in 3D, otherwise flat. | engine unit tests in CI (route choice, flat fallback, the env and command it execs); one real launch each way (`needs-owner-device`) |
| M40 | WHEN the glasses are unplugged or their mode is changed while a game runs, THE GAME SHALL keep running and nothing SHALL close it; the faces SHALL say that a restart is needed to change between 3D and flat. A flat launch SHALL never get 3D settings, and settings a route changed SHALL return to their earlier values (ruling 68). | Unplug mid-game: the game is still running on the laptop screen. Quit and Play again: flat, with the game's own settings as they were. | engine unit tests for apply and undo; on the device (`needs-owner-device`) |
| M11 | IN GAME MODE THE DECKY PLUGIN SHALL show, top to bottom: the glasses' state (not connected, normal mode, 3D mode), then the 3D Ready games with a 3D switch each (on by default), listed from the recipes shipped with the app so that a new recipe adds its game with no change to the panel (rulings 26, 62, 79). | The panel as described, each switch working from the QAM. | engine unit tests (`rows`, `view`); the panel is a thin TypeScript layer with no logic and is only typechecked in CI; on the device (`needs-owner-device`) |
| M24 | IN DESKTOP MODE THE FLAT TO 3D COMPANION APP (a pure Rust native window built on `iced 0.14` with a custom SteamOS-native dark design system, linked directly to `flat3d-inject` so all domain rules and copy stay in `crates/engine`, with no background service and games still launching from Steam) SHALL show a persistent live glasses status bar with an M40 mid-game restart guidance banner and four pages: **Setup** (guided first-run onboarding and `doctor` checks with fix hints), **Glasses** (connected display profile and connector diagnostics, a built-in SBS stereo calibration test pattern, and Xreal One Pro host controls for keep-awake, brightness, display settings, and 2D/3D mode requests where supported), **Games** (game cards listed from the shipped recipes so a new recipe adds its game with no change to the app, with store badge, cover-art tile, status pill, per-game 3D and SBS switches, live M41 depth slider, stereo presets to save, switch, and reset, and Undo), and **Logs** (search, errors-only filter, live tail, copy, and diagnostics bundle export). THE APP SHALL support mouse/touch, keyboard and gamepad navigation, an SBS-friendly 2D view mode readable while wearing the glasses in 3D mode, and optional in-app system tray / KDE menu-bar status indicator and desktop notifications for glasses connect, 3D switch, and M40 alerts (active only while the app is open, with no background service) (rulings 29, 62, 79). | Each page, live control, calibration pattern, host control, input mode, and optional tray/notification works from the app window on the Z13. | `cargo test` of the app's state and `update` functions and `cargo check` of the window in CI; on the device (`needs-owner-device`) |
| M30 | WHEN a recipe reaches `works-now`, THE DECKY PLUGIN SHALL add `flat3d-run %command%` to that game's Steam launch options through Steam's client API, keeping whatever was already there (for example `mangohud`), and SHALL keep a Steam collection `3D Ready` holding exactly the works-now games whose 3D switch is on; turning the switch off leaves the launch option (the wrapper reads the switch), and undo removes only our part of the line; cover art is never changed (rulings 27, 29, 37). | The works-now 1.0 games on Steam carry the option and sit in `3D Ready` (Alan Wake 2 is not a Steam game: M32); switching one off removes it from the collection and it plays flat. | engine unit tests for adding and removing the option (`launch_options.rs`) and the collection diff (`collection.rs`); on the device (`needs-owner-device`) |
| M41 | WHILE a 3D-ready game runs on its stereo route (launched in 3D, M9), THE DECKY PLUGIN AND THE APP SHALL show for that game a depth slider (3DS style; 0 is flat), a 3D switch and an SBS switch, and THE GAME'S ROUTE SHALL apply a change within one second without a restart: the slider sets the eye separation, 3D off draws the centre view in both halves, and SBS off draws the game's normal flat picture where the route can (otherwise the faces say a restart is needed, M40). For a game launched flat, the faces SHALL show these controls as needing a restart and SHALL change nothing in the running game (M9, M40). THE ENGINE SHALL keep each game's last depth and use it at the next launch (ruling 79). | Mid-game, moving the slider in the QAM changes the depth in the glasses within a second; 3D off and on works the same way; quit and Play again: the same depth. | engine unit tests for the per-game control record and the saved depth; on the device (`needs-owner-device`) |
| M19 | EVERY 1.0 GAME SHALL play with a gamepad through Steam Input (ruling 2026-10-31). | Each game's on-device test is played on the gamepad. | on the device (`needs-owner-device`) |
| M2 | BEFORE anything is injected into Spider-Man 2 (Steam 2651280), IT SHALL be shown to play offline (PlayStation PC SDK check, #7, ruling 7). | Spider-Man 2 starts and plays with the network off. | #7's steps (`needs-owner-device`) |
| M7 | Spider-Man 2 SHALL play in true stereo in the glasses on the gamepad at the picture bar, through a fork of SM2VR (GPL-3.0) that keeps its two-eye rendering, drops its OpenXR output and head tracking, and writes side by side into the game's own frame (rulings 64, 69, 70). Our own port (#18-#23) is the fallback if SM2VR's stereo core does not run under Proton. | Swinging through the city in the glasses with depth; distant buildings sit apart between the eyes and HUD text sits at screen depth. | on the device (`needs-owner-device`) |
| M8 | A FULL SPIDER-MAN 2 PLAY SESSION (swinging, combat, a cutscene, a pause) SHALL run without dropped eyes or crashes. | The session as described. | on the device (`needs-owner-device`) |
| M12 | Spider-Man 2's recipe SHALL read `stereo-status: works-now` with its route and settings, so that the wrapper applies it (M9). | The recipe is in the repo, the engine reads it, and Spider-Man 2 appears in the 3D Ready games with a 3D switch. | engine unit test |
| M31 | 007 First Light (Steam 3768760, Glacier, DX12) SHALL play in true stereo in the glasses on the gamepad at the picture bar, with a `works-now` recipe. Planned route, untested: a proxy DLL of our own switches the engine's dormant VR device to its `stereo3d` mode and the two eye images go side by side into the game's own frame (ruling 64). Fallback: our own two-pass DX12 stereo (#11; never alternate-eye, ruling 78). | A mission section in the glasses with depth. | on the device (`needs-owner-device`); engine unit test for the recipe |
| M36 | BEFORE anything is injected into Death Stranding 2 (Steam 3280350, Decima), IT SHALL be shown to play offline, and its graphics API and any PlayStation overlay or account requirement SHALL be recorded (ruling 7). | The game starts and plays with the network off; the research note names the API. | on the device (`needs-owner-device`) |
| M37 | Death Stranding 2 SHALL draw true stereo through a camera hook of our own, built after hook-point research on the installed game (rulings 52, 71), and put both eyes side by side in the game's own frame, with the HUD at screen depth. Two real views only (ruling 78). | A capture shows distant terrain apart between the two halves and HUD text about 0 apart. | on the device (`needs-owner-device`) |
| M38 | Death Stranding 2 SHALL play in the glasses on the gamepad at the picture bar through a full session (a delivery, a fight, a cutscene, a pause), with a `works-now` recipe. | The session as described; the recipe is in the repo. | on the device (`needs-owner-device`); engine unit test for the recipe |
| M20 | ACE COMBAT 7 (Steam 502500, Unreal 4, DX11) SHALL play in true stereo in the glasses, a full sortie at the picture bar, with a `works-now` recipe. The route is chosen by research, without SteamVR (ruling 70): Unreal's own stereo emulation, or UEVR's stereo hooks with side-by-side output of our own. | A sortie in the glasses with depth. | on the device (`needs-owner-device`); engine unit test |
| M21 | Geo-11 SHALL run under Proton and its side-by-side output SHALL fill the glasses' 3840x1080 picture directly, with no viewer (ruling 64). | A Geo-11 game shows depth in the glasses. | on the device (`needs-owner-device`) |
| M22 | Control (Steam 870780, `Control_DX11.exe`) SHALL play with the community Geo-11 3D fix in the glasses at the picture bar, with a `works-now` recipe. | A mission section in the glasses with depth. | on the device (`needs-owner-device`); engine unit test |
| M32 | Alan Wake 2 (Epic only, run through Epic's SteamOS launcher; no Steam appid; Northlight, DX12) SHALL play in stereo in the glasses on the gamepad, with a `works-now` recipe. Route open: ruling 78 retires the planned alternate-eye hook, and no two-real-views route is known yet. A two-real-views hook of our own on the engine's camera class, loaded by a proxy DLL and writing side by side into the game's own frame (ruling 64), is the target; finding it is research. How the wrapper attaches to a game in Epic's launcher is found by research first (ruling 76). | A chapter section in the glasses with depth, each eye at 30+ real frames per second. | on the device (`needs-owner-device`); engine unit test for the recipe |

## Retired

Kept with their numbers so older notes that cite them still resolve. None is a 1.0 Must.

| # | Was | Retired |
|---|---|---|
| M1 | Step 0: unmodified SpidyVR on Spider-Man Remastered in the Quest 2. | 2026-12-06, ruling 65. |
| M3 | Our own Spider-Man 2 port gets inside the game (`render_probe`, exe hash and version). | 2026-12-06, ruling 69: the fallback plan (#18-#21), not a Must. |
| M4 | Our own port moves Spider-Man 2's camera sideways. | 2026-12-06, ruling 69: the fallback plan (#18-#21), not a Must. |
| M5 | Our own port renders two eye views every frame. | 2026-12-06, ruling 69: the fallback plan (#18-#21), not a Must. |
| M6 | Our own port shows same-frame pairs with clean eye images. | 2026-12-06, ruling 69: the fallback plan (#18-#21), not a Must. |
| M10 | The link service: WiVRn and adb come up on plug-in, with the Auto 3D switch. | 2026-12-06, rulings 57, 61, 62. |
| M13 | STAR WARS Zero Company: the offline check. | 2026-12-06, ruling 58: the owner finished the game. |
| M14 | Zero Company: two real views through UEVR or our own hook. | 2026-12-06, ruling 58: the owner finished the game. |
| M15 | Zero Company: the fixed 3D TV (UEVR 2D Screen Mode or the fixed-screen OpenXR layer). | 2026-12-06, ruling 58: the owner finished the game. The layer also falls to ruling 64. |
| M16 | Zero Company: a full mission in the headset. | 2026-12-06, ruling 58: the owner finished the game. Its by-hand route is in the roadmap's 2026-11-18 note. |
| M17 | Zero Company: its recipe at works-now. | 2026-12-06, ruling 58: the owner finished the game. |
| M18 | Unplug mid-game: the 2-minute grace, Stop 3D, Start 3D / Stop 3D by hand. | 2026-12-06, rulings 57, 61, 62. M40 keeps "the game keeps running". |
| M23 | Planet of Lana with its Geo-11 fix. | 2026-11-11, ruling 43; `after-1.0`. |
| M25 | Quest Tether's link, ported to Rust. | 2026-11-10, ruling 42. |
| M26 | Headset battery and temperature with heat toasts. | 2026-12-06, rulings 57, 61, 62. |
| M27 | A multi-hour session keeps the link service's memory flat. | 2026-12-06, rulings 57, 61, 62. |
| M28 | One adb and Flat to 3D's own udev rule. | 2026-12-06, rulings 57, 61, 62. |
| M29 | The read-only Quest Tether line. | 2026-12-06, rulings 57, 61, 62. |
| M33 | Forza Horizon 6. | 2026-11-11, ruling 45; `after-1.0`. Ruling 7's "not safe" stands. |

## Won'ts

- The Quest 2, WiVRn, adb and any other headset in 1.0 (ruling 56); Steam Frame support (#12). All `after-1.0`.
- SteamVR, with or without VRto3D (ruling 70). A viewer program, a one-eye picture on the laptop, a Play in 3D button, and any software switching of the glasses' mode (rulings 62-64; none is known, ruling 68).
- Any game other than the six as a 1.0 Must. Animal Crossing: New Horizons (through its emulator fork) and Mafia: The Old Country get recipes and appear in the faces' game list with the same controls, outside 1.0 (ruling 79). Also out: STAR WARS Zero Company (finished, ruling 58), Planet of Lana and Forza Horizon 6 (`after-1.0`), the Uncharted collection (#13), Hades and Hades II (no 3D world), any game that is online-only or has anti-cheat, and any paid or paywalled tool, R.E.A.L. VR included (rulings 7, 8, 16).
- #8's big-bucket tests on games outside 1.0; #9's fixed-screen OpenXR layer; #11 own stereo for DirectX 12 games outside the six (its 007 First Light part is M31's fallback).
- Heroic (ruling 76).
- Windows or Mac as the render machine (rulings 1, 2, 60).

## Problem

Installed PC games only play flat. The free VR mods that exist steer the camera with the head and need a VR headset and a VR runtime. True stereo on 3D glasses needs a per-game route, and nothing launches it from Game Mode.

## Solution

Make each game draw true stereo and put both eyes side by side in one 3840x1080 picture, which the glasses split themselves. Spider-Man 2 starts from the SM2VR mod, 007 First Light from the engine's dormant stereo mode, Death Stranding 2 and Alan Wake 2 from camera hooks of our own, Control from its Geo-11 fix, ACE COMBAT 7 from Unreal's own stereo or UEVR's hooks. Where a VR mod exists, only its stereo hooks are used; its VR output is dropped. One Rust engine wraps the six so that 3D disappears into Steam: a launch wrapper on each 3D-ready game plays it in 3D when the glasses are in 3D mode and flat when they are not. A Decky panel and a small iced app show the glasses' state and the per-game 3D switches.

## User stories

1. As the owner, I want to sit with a controller and play Spider-Man 2, 007 First Light, Death Stranding 2, ACE COMBAT 7, Control and Alan Wake 2 with real depth in the glasses, without head-steering.
2. As the owner, I want to set the glasses to 3D mode and press Play in Steam as usual, so that 3D needs no extra step, no terminal and no separate launcher.
3. As the owner, I want the same Play button to play flat when the glasses are off or in normal mode, so that nothing has to be undone by hand.

## Implementation decisions

- The rulings in `docs/notes/DECISIONS.md` are binding. Rulings 56-72 (2026-12-06) replace the Quest 2 parts of the older ones: the Z13 and SteamOS only, true stereo only, the Xreal One Pro in 3D mode, 1920x1080 per eye at 30+ real frames, offline only, free and open-source tools only.
- **The glasses are a display** (rulings 57, 67, 68). In 3D mode they appear as one 3840x1080 display; in normal mode as a 1920x1080 one. The owner switches the mode on the glasses; no software switch is known. Screen size, distance and anchoring are the glasses' own settings. The engine reads the connected displays to tell the three states (M35). What is known and not yet checked on the device is in the roadmap's glasses track.
- **Side by side in the game's own picture** (ruling 64): routes of our own write both eyes into the game's frame. There is no viewer, no capture and no second display. An open-source VR mod is forked for its stereo hooks and made to do the same; SteamVR is never used (ruling 70).
- **No background service** (rulings 57, 61): the wrapper checks the glasses at launch. The Quest-only code leaves `main` after the tag `quest-wivrn-last`.
- Controls: a gamepad through Steam Input for every game (ruling 2026-10-31).
- Each game track starts with an offline check where it is still owed, then hook-point research on the installed game (ruling 52), then its route.
- Spider-Man 2 follows ruling 69; `docs/spiderman2/plan.md` Steps 2-7 are the fallback. The DLLs build on the Z13 with clang-cl + xwin (ruling 21).
- Alternate-eye rendering is never used (ruling 78, superseding 44): every game draws two real views in the same frame.
- ACE COMBAT 7 is not installed today (its library drive isn't mounted). Spider-Man 2, 007 First Light and Death Stranding 2 are installed on the Z13.
- **Two faces, one engine** (rulings 39, 40, 62): the iced app links the engine crate; the Decky plugin's backend is the engine binary called with `--json`, and its TypeScript panel has no logic. Every word, colour, sort order and rule the faces show is an engine function. Shape: `docs/code-map.md`.
- **The engine is Rust** (ruling 2026-10-26): one Cargo workspace; engine `crates/engine` (package `flat3d-inject`, binaries `flat3d-inject` and `flat3d-run`). Game DLLs are C++ or Rust, cross-built for Windows.
- **Recipes and display profiles are data files in this repo** (`recipes/`, `displays/`), versioned with the code, shipped with the app and read by the engine.

## Testing decisions

The engine is tested without games or hardware, with `cargo test --workspace`: Steam library parsing on sample files, recipe loading, the glasses' state from sample connector data, and the wrapper's choice of 3D or flat. Every route step has its own on-device session under `sessions/`.

## Further notes

For a local readiness report, run `flat3d-inject doctor`.

Platforms (R04): Linux (SteamOS) as the host only. The game DLLs are Windows binaries cross-built on Linux and run under Proton. Mac and Windows hosts are out (rulings 1, 2, 60).

## Prior art

The upstream and the peer list are in [`PEERS.md`](PEERS.md) at the repo root.
