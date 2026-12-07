# Roadmap: six games in 3D on the glasses

Where the project stands and what comes next. The spec is [SPEC.md](../SPEC.md), the words are in [GLOSSARY.md](../GLOSSARY.md), the code map is [code-map.md](code-map.md).

**1.0 scope (re-planned 2026-12-06, rulings 56-72; re-approved by the owner the same day):** the Xreal One Pro glasses replace the Quest 2. Steam is the launcher: with the glasses in 3D mode, Play gives true stereo, both eyes side by side; otherwise the same Play button plays flat. Six games in this order (ruling 59): Spider-Man 2, 007 First Light, Death Stranding 2, then ACE COMBAT 7, Control, Alan Wake 2. STAR WARS Zero Company is out (finished). Out of 1.0: the Quest 2 and every other headset, SteamVR, the viewer, the link service, the laptop mirror, Planet of Lana, Forza Horizon 6, Steam Frame.

## The 1.0 play round trip

1. **Glasses on.** Plug the glasses into the Z13 and set them to 3D mode in their own menu (or with the Quick Button). They reconnect as one 3840x1080 display. Nothing runs in the background.
2. **Press Play** on a 3D Ready game in Steam. The wrapper `flat3d-run` sees the glasses in 3D mode and the game's 3D switch on, applies the recipe's route and starts the game (M9, M35).
3. **Play.** The game draws two views side by side; the glasses show the left half to the left eye and the right half to the right. Screen size and anchoring are the glasses' own settings (ruling 67).
4. **Anything else is flat.** Glasses off or in normal mode, or the switch off: the game runs unchanged. Unplugging mid-game never closes the game; a restart changes between 3D and flat (M40).

<a id="where-it-stands"></a>

## Where it stands (2026-12-06)

- **The plan changed today.** A grilling session with the owner produced rulings 56-72. Nothing below has run on the glasses yet.
- **What exists in `main`** was built for the Quest 2: the link service (adb, WiVRn, health), the OpenXR viewer, the Headset pages, and routes that hand their picture to the viewer. Rulings 61 and 64 delete those after the tag `quest-wivrn-last`. What stays: the Steam library scan, recipes, the per-game switches, the wrapper, launch options, the 3D Ready collection, apply and undo, `doctor`, both faces' frames, packaging, the Windows cross-build and the reverse-engineering tools.
- **Installed on the Z13:** Spider-Man 2 (2651280), 007 First Light (3768760), Death Stranding 2 (3280350). ACE COMBAT 7 is not.
- **Research already done:** 007 First Light F1 (offline) and the hook tables under `docs/hooks/`; the Spider-Man 2 address map (`games/spiderman2/map.toml`); Alan Wake 2's Heroic files.
- **Code map drift** found in today's audit is fixed in [code-map.md](code-map.md#audit-2026-12-06).

### What is known about the glasses (not yet checked on the device)

From Xreal's documentation and a tested report on the sister model (the One Pro itself has no Linux report):

- 3D mode is switched in the glasses' menu: Full SBS (3840x1080) or Half SBS (1920x1080, squeezed). It returns to normal after the glasses restart. No software switch is known.
- Each mode change drops the display for about 2 seconds and it comes back with a different EDID: normal mode offers 1920x1080 and 1920x1200 at 60, 90 and 120 Hz; Full SBS offers a single 3840x1080 mode.
- **Checked on the device in Desktop Mode, 2026-12-06** ([device log](notes/device-log.md)): 3D mode is one 3840x1080 mode at 60 Hz; the switch drops the display for 1.87 s; the EDID ids are the same in both modes, so the mode list tells them apart; each half reaches its own eye, depth reads correctly, and anchoring, size and distance all work in 3D mode.
- Open: Game Mode (whether gamescope picks 3840x1080 by itself and what it does during the drop). The rest of X0 answers it.
- Geo-11's side-by-side is half-width inside the game's resolution, so Control must run at 3840x1080 for full width per eye (untested).
- UEVR has no side-by-side output of its own, and SteamVR is not used (ruling 70), so ACE COMBAT 7's route needs research.

## Tracks

Every track's device steps wait for X0. Issue numbers are the existing ones where a step maps onto one; the issues were filed, closed and re-cut on 2026-12-06.

### Glasses and engine (first)

| Step | What | Must | Issue |
|---|---|---|---|
| X0 | Device check: the glasses in 3D mode under Game Mode and Desktop Mode; a side-by-side test picture; record refresh rate, anchoring, what gamescope does on the mode change | M34 | #427 (`needs-owner-device`) |
| X1 | Tag `quest-wivrn-last`, then delete the Quest-only code: `link*`, `watch*`, `health`, `setup` (WiVRn), the udev rule, the adb build, the Quest Tether line, `crates/viewer`, `crates/ui-layer`, the virtual-display helpers nothing calls (`eye_view.rs`), the Heroic reader and wrapper setting (`heroic.rs`, `heroic_wrapper.rs`, ruling 76), the dead first wrapper path (`prepare`, `run`, `exec_spec`), and their tests, units and packaging (ruling 73) | - | #428 (link service), then #429 (viewer, UI layer), then #430 (Heroic, the dead wrapper path); the tag is on `main` |
| X2 | Glasses state in the engine: read the connected displays, three states, `displays/xreal-one-pro.display` (replaces `headsets/`) | M35 | #431 |
| X3 | The wrapper decides by the glasses' state at launch; no snapshot file, no OpenXR env | M9, M40 | #432 (with A1) |
| X4 | Faces: panel and app show the glasses' state and the switches; Headset page, Auto 3D, Start/Stop, health and toasts removed | M11, M24 | #438 (app), #439 (panel); #122 and #131 close with them |
| X5 | `doctor` and setup for the new world: the glasses' state, no WiVRn or adb checks | M24 | #315 |

### Architecture (ruling 77)

From the architecture review of 2026-12-06. Each step deepens a part that stays; none starts before X1. These A steps are not ACE COMBAT 7's steps, which are written AC7-A1 to AC7-A4 below.

| Step | What | Replaces | When |
|---|---|---|---|
| A1 (#432) | **One launch decision.** One module answers "3D with this route, or flat for this reason" from the glasses' state, the 3D switch and the recipe; the wrapper, the faces' rows and the 3D Ready collection all ask it | the decision made in five places (`wrapper::plan`, `check_injectable`, `prepare_with_route`, `flat_reason`, `three_d_ready_appids`, which ignores the switch) | X2, X3 |
| A2 (#433, #434) | **A route seam.** One interface per route (id, allowed settings, what to fetch, apply, undo), one module per route; recipes name the route with the exact `route` key (ruling 74) | 13 matches on the route across `injectors.rs`, `recipes.rs` and `wrapper.rs`, four apply shapes, substring matching of `stereo-route` | before S2, F7, D6 |
| A3 (#435) | **One change journal.** Everything a route or store changes (files, folders, INI keys, launch options) is recorded in one journal that can undo it; the old undo format is not read (ruling 75) | `UndoRecord` plus three private rollbacks, the env file, `LaunchRecord`, `ini_patch`'s own record | after A2; M40 |
| A4 (#436, #437) | **A store seam.** One installed-game concept keyed by store; each store module owns scanning and putting the wrapper on a game. Steam is built; Epic waits for ER | six branches on the store, the fake Steam game with appid 0, `steam.rs`'s four jobs in one file (#390 folds in) | any time after X1 |
| A5 (#438, #439, #440) | **One engine-to-faces contract.** The app calls the engine crate for everything; the panel's types are generated from `api.rs`; the command table drives dispatch; setup wording moves into the engine | `row_from_json` and `types.ts` copied by hand, the dispatch match beside `COMMANDS`, the pass-through `cli/` files | with X4 |

### Spider-Man 2 (ruling 69)

| Step | What | Must | Issue |
|---|---|---|---|
| S1 | Offline check | M2 | #7 |
| S2 | Fork SM2VR: build it with clang-cl + xwin, strip OpenXR and head tracking, load it under Proton and show that its two-eye rendering runs | M7 | #441 |
| S3 | Write both eyes side by side into the game's frame at 3840x1080; on the glasses at the picture bar | M7 | #442 (`needs-owner-device`); needs #427 |
| S4 | Full session | M8 | #23 |
| S5 | Recipe at works-now, the route in the engine | M12 | #29 |
| fallback | Our own port, Steps 2-7 of [the plan](spiderman2/plan.md), with Step 2r's research (#283) | - | #18-#23, #283 stay open, not scheduled |

Step 0 (#5), the SpidyVR version move (#155) and the OpenXR worker (#22) are closed (rulings 64, 65).

### 007 First Light

F1 is done. FR (#288), F2 (#291) and F3 (#294) are unchanged. F4 (#295) now writes the two eye images side by side into the game's own frame. F6 (#297) is a mission in the glasses, with no viewer. F7 (#298) is the route and recipe. Fallback: #11.

### Death Stranding 2 (ruling 71)

| Step | What | Must | Issue |
|---|---|---|---|
| D1 | Offline check; record the graphics API and any PlayStation overlay or account need | M36 | #443 (`needs-owner-device`) |
| DR | Hook-point research on the installed game (ruling 52): the camera and projection path, the present hook, into `docs/hooks/3280350-death-stranding-2.md` | - | #444 |
| D2 | One-eye camera shift | M37 | #445 |
| D3 | Two views (or alternate-eye) side by side in the game's frame | M37 | #446 |
| D4 | HUD and video at screen depth | M37 | #447 |
| D5 | Full session in the glasses | M38 | #449 (`needs-owner-device`) |
| D6 | Route in the engine, recipe at works-now | M38 | #448 |

### ACE COMBAT 7, Control, Alan Wake 2 (after the first three)

- **ACE COMBAT 7:** AC7-A1 (#40) install and offline; AC7-A2 (#41) becomes route research without SteamVR (Unreal's own stereo emulation as on Zero Company, or UEVR's stereo hooks with side-by-side output); AC7-A3 (#42), AC7-A4 (#47).
- **Control:** G1 (#43) Geo-11 under Proton; G2 (#44) is closed (no viewer); G1 now includes running the game at 3840x1080 so Geo-11's side by side fills the glasses; G4 (#46), G4b (#49).
- **Alan Wake 2:** W2-W7 (#293, #289, #299-#303) unchanged except that W4 writes side by side into the game's frame and W7 is in the glasses. Heroic is out (ruling 76): a research step ER (#450) finds where Epic's SteamOS launcher lists installed games and how a game is wrapped there, before the Epic side of the store seam (A4) is built; #277 and #356 are closed; #386 and #387 wait for ER.

## What's next

1. X0 (#427) on the device and X1 (#428, then #429, #430) in parallel; then X2 (#431), A1 (#432) and A2 (#433, #434).
2. S2 (#441), D1 (#443), DR (#444) and ER (#450) can start at once (S1, #7, and FR, #288, were finished in November); S3 and every other device step wait for X0.

## History: the Quest 2 plan (to 2026-11-18)

Everything below was written for the Quest 2, WiVRn and the viewer. It is kept for its research and results. Where it disagrees with the sections above, the sections above win.

## Today (2026-11-18): Zero Company in 3D, and what that changes

**First real game in the headset.** STAR WARS Zero Company ran in 3D on the Quest 2 over WiVRn, at 1440x1440 per eye and a steady 60 fps at the viewer from about 30 real frames, using lsfg-vk 2x frame generation. The owner confirmed depth, aspect and size. It was set up by hand and is not a product feature yet. No full mission has been played through, so Z4 stays open.

**The route is not the one planned.** It uses Unreal's own fake stereo (`r.EnableStereoEmulation`) on a headless gamescope display of 2880x1440, read over PipeWire by `flat3d-viewer`, with a Vulkan layer that gives the flat UI stereo depth. UEVR (Z2) is not part of it. M14, M15, M17 and the Z steps below still describe UEVR until SPEC is changed. M16, the full-mission bar, applies to any route.

**Owner decisions today:**

- A running game is never closed for the player. Turning 3D off or losing the headset stops only the headset view.
- Every game on the virtual-display route shows one eye on the laptop automatically for the whole 3D session.
- Graphics settings return to their pre-3D values, and a flat launch never gets 3D settings.
- The desktop app gets one per-game button: **Play in 3D** or **Bring back to laptop**. This would change rulings 25 and 29. Both rulings and SPEC M18 and M24 stand as written until the owner approves #407.
- Game, headset and OS data live in this repo and ship with the app.

| Work | Issues | State |
|---|---|---|
| Virtual-display route: settings patch and restore, gamescope launch | #399, then #400 | #399 merged (PR #414); #400 not started |
| One-eye laptop window: crop and pointer map, PipeWire window, keyboard and mouse | #401, then #402 and #403 | #401 merged (PR #415); #402 and #403 not started |
| 3D on/off: state model, desktop button, Decky, SPEC and rulings | #404, then #405, #406, #407 | #404 passed review, waiting to merge (PR #416); #405 and #406 not started; #407 waits for the owner's approval |
| Package the UI layer, clean up the prototype | #408, then #409 | #408 passed review, waiting to merge (PR #419); #409 not started |
| App data: Zero Company recipe, headset profiles, system profiles | #410, #411, #412 | #411 (PR #420) and #412 (PR #418) passed review, waiting to merge; #411's route call is still owed; #410 not started |

**Still in the way:**

- Gamescope 3.16.30 segfaulted in the Radeon Vulkan driver during a mirror test, about 13 seconds after a stream started, and took the game with it. The cause is unknown. Starting and stopping stream readers against a test app did not reproduce it. #402 must prove the viewer and laptop window can run together for 30 minutes.
- The viewer fixes (#417) and the packaged UI layer (#408) are not in `main` yet. Until #417 lands, the viewer's recentre signal can end its OpenXR session.
- #392's fixes are merged (PR #393), but Q3 (link smoke) still has to pass on the device.


## Where it stands (2026-11-16)

The 1.0 path is the six Favorites in SPEC.md, in order by readiness (rulings 43-47). Each game track starts its hooking with a hook-point research step on the installed game (ruling 52, [below](#hook-point-research-ruling-52)). After 1.0 (kept, not sized): #4, #8, #9, #11, #12, #13, #14, and Planet of Lana's #45 and #48 (labelled `after-1.0`); #11 names 007 First Light and Alan Wake 2, now 1.0 games, so it needs re-cutting; Forza Horizon 6 is after 1.0 too (ruling 45) and has no issue. The stores ruling 55 leaves out of 1.0 are `after-1.0` too: Microsoft Store / Game Pass #357, Mac App Store #358, Battle.net #359 (1.0 builds Steam and Heroic/Epic in #356).

**Roadmap v2, `main` at `3025963`.** The per-WP table with PR numbers is [`progress.md`](plans/roadmap-v2/progress.md); the waves are [below](#waves). One bullet per wave:

- **Wave 0:** WP-00 fmt and clippy gate (#201, closes #183).
- **Wave 1:** WP-01a-d workspace reshape and frozen bones (#202, #204, #206, #207), WP-02 repo tooling (#203), WP-25a docs check (#205).
- **Wave 2:** WP-03 (#243), WP-04 (#249), WP-05 (#244), WP-06 (#247), WP-07 (#245), WP-11 (#248), WP-12 (#246), WP-13 (#215), WP-14 (#217), WP-16 (#250), WP-17 (#218), WP-18 (#220), WP-20 (#219), WP-21 (#221), WP-22 (#222), WP-23 (#230), WP-24 (#231), WP-25b (#252).
- **Wave 2b (ruling 42):** WP-35 the adb choice in `link/adb.rs` (#279), WP-36 the tether out of the link service (#284), WP-37 gnirehtet out of the faces, Setup, install and packaging, and the app's own udev rule (#309, #314).
- **Wave 3:** WP-08 (#233), WP-10 (#253, superseded by ruling 42, its code removed by WP-36), WP-15 (#236), WP-19 (#234), WP-26 (#237), WP-27 (#268), WP-28 (#267), WP-30 RE tooling and the address map (#310).
- **Wave 4:** WP-09 watch service, the 3D half (#312), WP-29 `doctor` and `setup` (#317), WP-31 the wrapper applies the route (#313), WP-32 (#251), WP-33 (#272).
- **Wave 5:** WP-38 the Quest Tether status line, read-only: PR #318, merged (the code half of #227; #227's Done-when was revised by the owner ruling).
- **Wave 6:** WP-34 the docs sync after the pass (#319, this change). WP-39 is after 1.0, in no wave.
- **After the pass (2026-11-16):** the Heroic files for Alan Wake 2 checked on the handheld, except the wrapper entry format and the wrapper launch test (#330, refs #277); Zero Company's `uevr-exe` confirmed as the `Binaries/Win64` exe with no Shipping suffix (#331, closes #276); the G1 and G2 sessions name Control, with Planet of Lana's session, pin and seed kept for after 1.0 (#332, closes #329).
- **Device work pending: Q0-Q16** ([below](#owner-device-queue)). Every merged WP with a device half says `Refs`, so its issue stays open until its Q row passes (ruling D5).

Not built in this pass: the `port` route (#27b, NP-1). CI runs on GitHub-hosted `ubuntu-24.04` runners (ruling 48, #270). Spider-Man 2 Step 1 is done except for the full-hash manifest; see [the workbench](workbench.md). Device sessions are defined in `sessions/*.toml` and run with `tools/session/session.py`; `flat3d-inject doctor` is the local readiness report.

## Development stages

The game tracks below need the owner's devices; the engine, app and packaging stages can be built by satellites now and run alongside them. `needs-owner-device` issues wait for a session with the headset.

| Stage | What | Done | Open |
|---|---|---|---|
| E1 Engine core | Steam games, recipes, the shared JSON shape (`api.rs`), `--json` CLI, the catalog join and `list` / `status` | **Done:** #24, #58-#63; WP-00 fmt and clippy gate (#201, closes #183); WP-01a-d workspace reshape and frozen bones (#202, #204, #206, #207); WP-07 `list` and `status` (#245) | parents #25, #50 (closable) |
| E2 Link (WiVRn half) | WiVRn without its window, `adb reverse`, the app on the Quest; Stop 3D | **Done:** #64, #65, #66; WP-12 Stop 3D twice is safe, WiVRn server and Quest app detection (#246) | Q3 link smoke on the device. WP-35 moved the adb choice to `link/adb.rs` (#279) |
| E3 Injectors | the routes: `uevr.rs`, `geo11.rs`, `port.rs`; each returns the environment for the wrapper; dispatch and `inject <appid>` | #83, #51's fake-prefix half (#196); WP-13 pinned fetch (#215); WP-14 UEVR route files (#217); WP-15 `flat3d-uevr-inject.exe` and `tools/build-win.sh` (#236); WP-16 Geo-11 route, pure half (#250); WP-27 `inject`, `ensure_applied`, `undo` and the `setup fetch` function (#268); WP-31 the wrapper applies the route (#313); `plan_files` ignores stale cache folders (#323) | #27b the `port` route (`port.rs` is a stub, NP-1); device halves #51 (Q2, Q6) and #52 (Q9). Follow-ups from the merged verdicts: **WP-16:** `geo11::plan_files` no longer picks a stale version folder or a leftover `.tmp` folder from the fetch cache (#323, closes #307). **WP-14:** the `uevr-profile` pin install is merged (#278, closes #275) |
| E4 Undo and launch options | `route_of`, the `flat3d-run` word in launch options, the undo record and its steps, `undo <appid>` | **Done:** #79-#82, #84; WP-20 `add_wrapper_at` (#219); WP-27 `save_record`, `put_back` and the `undo` command (#268) | Follow-up from WP-27's verdict, code half done in #325: the record gains the `created-dir` line (ruling 54), so undo also removes the folders the apply step made (the UEVR profile folder, Geo-11 subfolders), deepest first and only when empty; the clean undo on the device is part of Q6 and Q9 |
| E5 Link service | `flat3d-inject watch`: track-devices, plug/unplug/grace state machine, state file, event ring, run records, settings, link command parsing | #85-#94, #119 (`watch::run`); WP-08 link commands wired (#233, refs #120); WP-09 watch service correctness, the 3D half (#312, refs #305) | Q3 |
| E6 Tether | **Removed (ruling 42, 2026-11-10).** Was: gnirehtet reverse tether ported from Quest Tether. Only the adb choice stays (WP-35, `link/adb.rs`). The closed issues are history | #95-#104, #124 (history); WP-10 tether plans and runner errors (#253, superseded by ruling 42); WP-35 (#279, closes #224); WP-36 (#284, closes #225); WP-37 (#309, #314, refs #226) | #125's tunnel, heal, throughput and soak parts are not planned |
| E7 Health | battery and temperature zones, toast gate; the throughput and soak summary left with the tunnel (ruling 42) | **Done:** #105-#108; WP-11 health loop (#248); WP-36 cut the loop back to the battery poll and toasts and deleted the stats module (#284) | |
| E8 Wrapper | `flat3d-run`: plan, exec spec, run | **Done:** #109, #110, #126; WP-31 the route step through `injectors::ensure_applied` (#313) | Q6, Q9, Q10 on the device |
| E9 Face data | 3D Ready collection diff, new toasts, health/speed/uptime wording, the view commands | **Done:** #113, #114, #115; WP-28 view commands (#267, closes #121, #75); WP-36 took out the tunnel and speed wording (#284) | |
| E10 Face rules | status labels and colours, link wording, game rows, headset buttons and logs | **Done:** #74, #75, #77; WP-03 `rows` (#243, closes #76); WP-06 log lines (#247) | |
| I Install | user unit text, install/uninstall plans and their execution, Quest app check | #111, #112; WP-20 install execution (#219, refs #128); WP-37 its own udev rule and no gnirehtet (#309, #314); WP-29 `doctor` and `setup` (#317, refs #315) | #128's device half (Q3); Q4 `doctor` baseline |
| A App (iced) | crate and CI, the four pages' state, views, main wiring | #78 (PR #197); WP-04 Headset page (#249, closes #116); WP-05 Setup page (#244, closes #118); WP-23 Games page (#230, closes #117); WP-06 Logs page (#247); WP-33 views and main wiring (#272, refs #122, #123) | Q15 the window on the owner's device (#78, #122, #123); WP-38 the Quest Tether line (#318, merged). WP-37 removed the Tunnel switch and Setup step (#309, #314) |
| D Decky (thin TS) | the engine binary as the backend, the panel, launch-option sync, 3D Ready collection, toasts | WP-21 scaffold (#221, refs #130); WP-32 panel, launch sync, collection, toasts (#251, refs #131-#133) | Q14 on the device (#130-#134); WP-38 the Quest Tether line (#318, merged). WP-37 removed the Tunnel toggle (#309, #314) |
| P Packaging | pins, `build-tools.sh`, AppImage, Decky zip, all from one tagged commit; CI | WP-02 `tools/check.sh`, `packaging/pins` and `pin.sh` (#203); WP-22 packaging scripts (#222, refs #127, #129, #134); CI on GitHub-hosted runners (#270, ruling 48) | Q0 fills the `TBD-at-pin` pins (among them the `geo11` sha); Q1 tools build (#127); Q16 AppImage (#129). WP-37 dropped gnirehtet (#309, #314) |
| T Tooling and docs | docs check, docs scrub, device session runner, reverse-engineering tools | WP-25a docs check (#205); WP-25b docs scrub (#252); WP-24 session runner, stereo gates, `sessions/*.toml` (#231); docs-check fixes #254, #273; WP-30 RE tooling and the address map (#310, refs #19, #37) | Q12 the RE overnight run; WP-34 the docs sync after the pass (#319) |
| G Games | Zero Company -> ACE COMBAT 7 -> Control -> 007 First Light -> Spider-Man 2 -> Alan Wake 2 (tracks below) | WP-26 recipe seeds (#237, test fixtures only; `recipes/` has no `.recipe` yet); the SBS viewer's code: WP-17 (#218), WP-18 (#220), WP-19 (#234); research notes #260 (Alan Wake 2), #261 (Forza Horizon 6, after 1.0), #262 (ACE COMBAT 7), #263 (Control), #264 (007 First Light), #265 (Spider-Man 2), #266 (Zero Company) | #31-#44, #46, #47, #49, #5, #7, #18-#23, #29; 007 First Light #288, #290, #291, #294-#298 and Alan Wake 2 #289, #292, #293, #299-#303 (2026-11-12; #11 stays the 007 fallback); hook-point research #285-#289 and #283 (ruling 52); #45 and #48 (Planet of Lana) are `after-1.0` work |
| X Design pass (last, R04) | the shared design system over the running app and the Decky panel; `design-pass` issues | | after the rest |

**Critical path to a first end-to-end try (Zero Company, by hand):** a Zero Company recipe in `recipes/` -> the owner's sessions: Q2 (build and install the injector exe), Q5 (Z1 offline), then Q6 (Z2, UEVR live, #51's device half). The link commands (#120, WP-08), `inject` (#27a, WP-27), the UEVR route files (WP-14), the injector exe's code (WP-15) and the wrapper's route step (WP-31) are merged. The faces (A, D) and packaging (P) are not needed for that try: `flat3d-inject watch` run by hand (or `flat3d-inject install`) plus `flat3d-run %command%` in the game's launch options is enough.

## ACE COMBAT 7 track (added 2026-10-31)

ACE COMBAT 7 (Steam 502500): Unreal 4, DX11, UEVR with the Nexus "UEVR Compatibility Mod" profile. Not installed today (its library drive isn't mounted). Spec M20.

| Step | What | Depends on |
|---|---|---|
| A1 (#40) | Install it, check it runs under Proton offline | the drive |
| AR (#286) | Hook-point research on the installed game (ruling 52): the fake stereo device's view-offset and projection functions and the `Nimbus` classes the UEVR plugin hooks, by pattern (no PDB), into `docs/hooks/502500-ace-combat-7.md` | the install (ruling 51) |
| A2 (#41) | UEVR on AC7 under Proton through the Zero Company route; disable decoupled pitch (known AC7 fix) | Z2, Z3, AR |
| A3 (#42) | Full sortie in the headset at 30+ fps on the gamepad | A2 |
| A4 (#47) | Recipe at works-now | A3, #25 |

## Geo-11 track: Control (added 2026-10-31, Planet of Lana moved out 2026-11-11)

Geo-11 (free DX11 stereo driver, says Proton works) writes the two views side by side; an SBS screen viewer puts them on the fixed screen. Spec M21, M22.

Control is the one Geo-11 game left in 1.0 (ruling 43), so it takes G1, the first Geo-11 test, which was planned on Planet of Lana. What that changes: G1 now needs Control's community fix and `Control_DX11.exe`, and G4 no longer has a simpler game before it. `sessions/g1-geo11.toml` and `sessions/g2-viewer.toml` name Control (#329); `sessions/g3-lana.toml`, the `lana-fix` pin and the Lana recipe seed stay for Planet of Lana's after-1.0 work. The titles of issues #43 and #44 are the project manager's to change. The SBS viewer (G2) stays in 1.0: besides Control it is planned to show 007 First Light's and Alan Wake 2's side-by-side picture. Peers: Blackskydk/FlatToDepth, artumino/VRScreenCap (MIT).

| Step | What | Depends on |
|---|---|---|
| GR (#287) | Hook-point research on the installed game (ruling 52): the D3D11 entry Geo-11's proxy takes and which of the fix's shaders the current build still loads, into `docs/hooks/870780-control.md` | the install (ruling 51) |
| G1 (#43) | Geo-11 under Proton: Control (`Control_DX11.exe`) with the community 3D fix on the flat screen, check the SBS picture has depth | GR |
| G2 (#44) | SBS screen viewer: Geo-11's picture on the fixed screen in the headset (#9's viewer, in 1.0) | G1 |
| G4 (#46, recipe #49) | Control: `Control_DX11.exe` with the community 3D fix, in the headset at 30+ fps, recipe at works-now | G1, G2, #25 |

Moved out of 1.0 on 2026-11-11 (`after-1.0`): G3 (#45, recipe #48), Planet of Lana in the headset at 30+ fps with its recipe at works-now (was Spec M23). Its research ([games_group_a.md](notes/research/games_group_a.md#planet-of-lana)) and its recipe seed stay.

## New 1.0 games: 007 First Light and Alan Wake 2 (added 2026-11-11)

Ruling 43 added three games; ruling 45 moved Forza Horizon 6 to `after-1.0` the same day (ruling 7's "not safe" stands; its research note is kept). The two that stay have a planned route each from their research notes (one note per game under `docs/notes/research/games/`). Both routes are untested: nothing has run on the device. Their track issues were filed on 2026-11-12 from the notes' proposed issues (tables below).

| Game | Spec | Planned route (untested) | Fallback | Open |
|---|---|---|---|---|
| 007 First Light (Steam 3768760, Glacier, DX12), fourth in the order | M31 | a `dinput8.dll` proxy of our own switches the engine's dormant VR device to its `stereo3d` mode; the side-by-side picture goes to the SBS viewer (G2) | our own two-pass or alternate-eye DX12 stereo (#11) | whether the dormant mode still draws two real views |
| Alan Wake 2 (Epic only, through Heroic; no Steam appid; Northlight, DX12), sixth in the order | M32 | our own alternate-eye hook on the engine's camera class, loaded by a proxy DLL, into the SBS viewer (G2). Alternate-eye counts here because no workable two-real-views route is known (a two-pass render would double a GPU load the note already puts at its limit); the bar is 30+ fps per eye (ruling 44) | the NoMoreFlat OpenXR mod (also alternate-eye), only if its free build is published; it was not public on 2026-11-11 | recipes and the launch wrapper assumed a Steam appid; ruling 55 keys recipes by store and scans the Steam and Heroic/Epic libraries (#356) |

Both depend on G2 (#44), the SBS viewer, which Control needs first.

**007 First Light track** ([research note](notes/research/games/3768760-007-first-light.md)):

| Step | What | Depends on |
|---|---|---|
| F1 (#290) | Offline play, and the dummy VR device's log lines under Proton (note tests 1-3, no code). Done 2026-11-17: plays in offline mode under a shim that blocks outbound connections (the one network-off start, run 1, did not reach a window); the retail build logged no device lines; `user.ini` override showed no effect ([results](notes/research/games/3768760-007-first-light.md#results-of-tests-1-to-3-2026-11-17-290)) | - |
| FR (#288) | Hook-point research on the installed game (ruling 52): map `ZRenderVRDeviceDummy` (vtable, activate and set-mode methods, active flag, mode and IPD) and the loader hooks, into `docs/hooks/3768760-007-first-light.md` | the install (ruling 51) |
| F2 (#291) | Build ZKntSDK from source and load it under Proton | - |
| F3 (#294) | Probe mod: switch the device to `stereo3d`, report what is drawn | FR, F2 |
| F4 (#295) | Side-by-side output from the two eye images | F3 |
| F5 (#296) | Game logic flat and head fixed while the render device is in stereo | F3 |
| F6 (#297) | A mission in the headset at 30+ fps through the SBS viewer | F4, F5, G2 |
| F7 (#298) | A `glacier` route in the engine; recipe at works-now | F6 |

Fallback if F3 finds no two-eye picture: #11 (two-pass DX12 stereo).

**Alan Wake 2 track** ([research note](notes/research/games/epic-alan-wake-2.md)):

| Step | What | Depends on |
|---|---|---|
| W1 (#292) | Decided 2026-11-17 (ruling 55): recipes keyed by store (`epic:<app name>` here), the engine scans the Steam and Heroic/Epic libraries and writes Heroic's per-game wrapper setting; the build is #356; the Heroic files an engine would read are in [the Heroic files note](notes/research/games/epic-alan-wake-2-heroic-files.md) (#277, paths checked on the device except the wrapper entry format and wrapper launch test) | the owner |
| W2 (#293) | The launch path on the device, and a do-nothing proxy `version.dll` load check | - |
| WR (#289) | Hook-point research on the installed game (ruling 52): `rend::View`'s setters and `renderWorldInternal` from Control's exports and the lambda RTTI names, the present hook below Streamline, one RenderDoc capture of the view constants, into `docs/hooks/epic-alan-wake-2.md` | the install (ruling 51) |
| W3 (#299) | One-eye camera shift through the `rend::View` hook | WR, W2 |
| W4 (#300) | Alternate-eye render with a per-eye previous view, side-by-side out | W3 |
| W5 (#301) | HUD and video flat at screen depth | W4 |
| W6 (#302) | Apply and undo: `renderer.ini` and the proxy DLL | W1, W2 |
| W7 (#303) | A chapter section in the headset at 30+ fps per eye; recipe at works-now | W4, W5, W6, G2 |

## Hook-point research (ruling 52)

The owner, 2026-11-12: "Hook points should be steps in the build where research is done on the installed game to figure out how to hoook it." Asked when, he picked "Per game, before its port (Recommended)". So every game track has a research step on the installed game's binary that finds its hook points before any step that writes code against them. The games and the reverse-engineering tools are installed on the Windows desktop with the RTX 3090 Ti (ruling 51). SpidyVR's and peers' addresses (HEROVR, the UEVR fork's table, ZKntSDK, the research notes' own RVAs) are a checklist to verify, not a source (as R41 and #283 already asked).

**What each step outputs:** an address or pattern map in `docs/`. Its header gives the exe's file name, SHA-256, file version and store build (Steam build id, or the Epic version). One row per hook: what it is and which step uses it, its address (RVA), a unique byte pattern, how it was found (tool, method, date: PDB symbol, RTTI name, string reference, Ghidra Version Tracking, the xmatch matcher, a RenderDoc capture), and its status (`verified` or `lead`); a checklist column marks each peer or note address `agrees` or `differs`. No code uses a `lead`.

| Game | Step | Map | Before |
|---|---|---|---|
| STAR WARS Zero Company | ZR (#285) | `docs/hooks/2075800-star-wars-zero-company.md` | Z2, Z2b |
| ACE COMBAT 7 | AR (#286) | [hooks/502500-ace-combat-7.md](hooks/502500-ace-combat-7.md) | A2 |
| Control | GR (#287) | `docs/hooks/870780-control.md` (Geo-11's D3D11 entry and the fix's shaders) | G1 |
| 007 First Light | FR (#288) | `docs/hooks/3768760-007-first-light.md` | F3 |
| Spider-Man 2 | Step 2r (#283) | [spiderman2/address-map.md](spiderman2/address-map.md) | Step 3 ([plan](spiderman2/plan.md)) |
| Alan Wake 2 | WR (#289) | `docs/hooks/epic-alan-wake-2.md` | W3 |

## Zero Company track (first in 1.0, added 2026-10-31)

STAR WARS Zero Company (Steam 2075800): Unreal 5.6.1, DX12 only (vkd3d-proton), ProtonDB Platinum, no anti-cheat found, ships `SWZeroCompany.pdb`. A turn-based tactics game with an overhead camera, so stereo gives a tabletop look and 30 fps is plenty. Research: [games_group_a.md](notes/research/games_group_a.md#star-wars-zero-company). Spec Musts M13-M17.

**2026-11-18:** the game now runs in 3D by the virtual-display route ([today](#today-2026-11-18-zero-company-in-3d-and-what-that-changes)). The steps below are the original UEVR plan. Z1 and Z4 still apply; Z5 becomes #410.

| Step | What | Depends on | Must |
|---|---|---|---|
| Z1 (#31) | Offline check: link the EA account once, then play a mission with the network off | owner's Z13 | M13 |
| ZR (#285) | Hook-point research on the installed game (ruling 52): the fake stereo device's vtable and slots, `InitializeHMDDevice`, the HUD draw and the game build the UEVR fork checks, from the shipped PDB, into `docs/hooks/2075800-star-wars-zero-company.md` | the install (ruling 51) | M14 |
| Z2 (#32) | UEVR nightly under Proton: inject, Native Stereo then Synchronized Sequential; record what UE 5.6 does. Kaon (LorenDB/kaon) is the reference for installing UEVR into a Proton prefix | Z1, ZR | M14 |
| Z3 (#33) | 3D TV: test UEVR's 2D Screen Mode for per-eye depth; if it's flat, build the fixed-screen OpenXR layer (#9) | Z2 | M15 |
| Z2b (#34) | Fallback only if Z2 fails: our own UE 5.6 stereo hook from the PDB (lock the pose, fixed eye offset, two views), at the ZR map's addresses | Z2 failed, ZR | M14 |
| Z4 (#35) | Full mission in the headset at 30+ fps over WiVRn wired | Z3 | M16 |
| Z5 (#36) | Zero Company recipe (`works-now`, UEVR route and settings) and `flat3d-inject inject 2075800` | Z4, #25 | M17 |

Spider-Man 2 note (2026-10-31): HEROVR (lecutis7of9/HEROVR, [PEERS.md](../PEERS.md)) already shows Spider-Man 2 in stereo on Windows. Ruling: learn only, keep our port; its hook list is checked in [the address map](spiderman2/address-map.md#checked-against-herovrs-list) against our Ghidra results (#37), its clean-eye findings feed Step 5 (#21, [sm2-clean-eyes.md](notes/sm2-clean-eyes.md)), never as a source of addresses. SpidyVR 0.7.0's Proton + WiVRn path feeds Step 0 (#38).

Zero Company proves the headset chain, the link service and the `flat3d-run` wrapper on a real game while the Spider-Man 2 address mapping goes on.

## What's next

1. **The virtual-display route, one-eye window and 3D on/off** in [today's table](#today-2026-11-18-zero-company-in-3d-and-what-that-changes), #400 and #402 next.
2. **Waves** and **the owner-device queue**, below. WP-38 (#318) is merged, so the pass is done.
3. **Hook-point research** (ruling 52): ZR #285, AR #286, GR #287, FR #288, Spider-Man 2 Step 2r #283 and WR #289, each on the installed game before its track's first hook ([above](#hook-point-research-ruling-52)).
4. Continue Spider-Man 2's port steps in [the plan](spiderman2/plan.md), with Step 2r's map before Step 3. Reverse-engineering setup and the command live in [the workbench](workbench.md).

### Waves

From the index in [`03-wp-index.md`](plans/roadmap-v2/03-wp-index.md); status per WP in [`progress.md`](plans/roadmap-v2/progress.md). A WP never depends on a WP in its own wave, except the WP-01a → 01b → 01c → 01d chain; wave 2b runs after wave 2 and before wave 3.

| WP | Wave | Issue | Owner device |
|---|---|---|---|
| WP-00 | 0 | #183 | none |
| WP-01a | 1 | — | none |
| WP-01b | 1 | — | none |
| WP-01c | 1 | — | none |
| WP-01d | 1 | — | none |
| WP-02 | 1 | — | none (the real `pin.sh` run is Q0) |
| WP-25a | 1 | — | none |
| WP-03 | 2 | #76 | none |
| WP-04 | 2 | #116 | none |
| WP-05 | 2 | #118 | none |
| WP-06 | 2 | #121, #122 | none |
| WP-07 | 2 | #27 | Q3 |
| WP-11 | 2 | #125 | none |
| WP-12 | 2 | — | Q3 |
| WP-13 | 2 | #51, #52 | Q0 |
| WP-14 | 2 | #51 | Q6 |
| WP-16 | 2 | #52 | Q9 |
| WP-17 | 2 | #44 | none |
| WP-18 | 2 | #44 | Q10 |
| WP-20 | 2 | #128 | Q3 |
| WP-21 | 2 | #130 | Q14 |
| WP-22 | 2 | #127, #129, #134 | Q1, Q14, Q16 |
| WP-23 | 2 | #117 | none |
| WP-24 | 2 | #31, #5, #7, #155 | all Q rows run its sessions |
| WP-25b | 2 | — | none |
| WP-35 | 2b | #224 | none |
| WP-36 | 2b | #225 | Q3 |
| WP-37 | 2b | #226 | Q1, Q3, Q14, Q15 |
| WP-08 | 3 | #120 | Q3 |
| WP-10 | 3 | — (superseded, ruling 42) | none |
| WP-15 | 3 | — | Q2 |
| WP-19 | 3 | #44 | Q10 |
| WP-26 | 3 | — | none |
| WP-27 | 3 | #27 | Q6, Q9 |
| WP-28 | 3 | #121, #75 | none |
| WP-30 | 3 | #19, #37 | Q12 |
| WP-09 | 4 | #305 | Q3 |
| WP-29 | 4 | #315 | Q4 |
| WP-31 | 4 | #32, #51, #43, #52, #44 | Q6, Q9, Q10 |
| WP-32 | 4 | #131, #132, #133 | Q14 |
| WP-33 | 4 | #122, #123 | Q15 |
| WP-38 | 5 | #227 | Q14, Q15 |
| WP-34 | 6 | #319 | none |
| WP-39 | after 1.0 | #228 | none |

### Owner-device queue

From [§5](plans/roadmap-v2/02-queues-and-decisions.md), in order; the Driver column names the command per session file. `tools/session/session.py pending` lists the sessions with no PASS result yet.

| Q | What | Driver | Needs WPs | Closes |
|---|---|---|---|---|
| Q0 | record TBD shas (downloads) | `tools/session/session.py run sessions/q0.toml` (`packaging/pin.sh --all-tbd`, OD8; passes when no `TBD-at-pin` is left in `packaging/pins`) | 02 | K22 |
| Q1 | tools build | `tools/session/session.py run sessions/tools-build.toml` (`build-tools.sh` in the build container) | 22 | #127 |
| Q2 | injector exe | `tools/session/session.py run sessions/q2.toml` (`tools/build-win.sh --fetch-sdk`, network; running it is the owner accepting the SDK licence; then `tools/build-win.sh --install`) | 15 | — |
| Q3 | install + link smoke, unit, `list --json` | `tools/session/session.py run sessions/link-smoke.toml` | 07,08,09,11,12,20 | #26,#39,#128 |
| Q4 | doctor baseline | `flat3d-inject doctor --json` inside `tools/session/session.py run sessions/link-smoke.toml`; passes on exit 0 (a red report exits 1, ruling D4) and when the `quest-app` line shows a version | 29 | — |
| Q5 | ZC offline | `tools/session/session.py run sessions/z1-offline.toml` | 24 | #31 |
| Q6 | UEVR live | `tools/session/session.py run sessions/z2-uevr.toml` | 14,15,27,31 | #32,#51 |
| Q7 | ZC screen/mission/recipe | `tools/session/session.py run sessions/z3-screen.toml`; `tools/session/session.py run sessions/z4-mission.toml`; `tools/session/session.py run sessions/z5-recipe.toml` | Q6 | #33,#35,#36 |
| Q8 | AC7 | `tools/session/session.py run sessions/a1-install.toml`; `tools/session/session.py run sessions/a2-uevr.toml`; `tools/session/session.py run sessions/a3-sortie.toml` (OD8 prereqs) | Q6 | #40,#41,#42,#47 |
| Q9 | Geo-11 | `tools/session/session.py run sessions/g1-geo11.toml` (fps.py, disparity.py) | 16,27,31 | #43,#52 |
| Q10 | viewer | `tools/session/session.py run sessions/g2-viewer.toml` (built with `--features xr,capture` in the build container) | 17,18,19,31 | #44 |
| Q11 | Control (Lana after 1.0) | `tools/session/session.py run sessions/g4-control.toml` (Control, #46, #49); `sessions/g3-lana.toml` stays for Planet of Lana after 1.0 (#45, #48) | Q9,Q10 | #46,#49 (#45,#48 after 1.0) |
| Q12 | RE overnight | `tools/session/session.py run sessions/q12.toml` (`tools/re/analyze.sh all`, then `tools/re/fill_map.py --check`) | 30 | #19 (advances #37) |
| Q13 | SM2 offline, Step 0, Spidy 0.7.0 | `tools/session/session.py run sessions/sm2-offline.toml`; `tools/session/session.py run sessions/step0.toml`; `tools/session/session.py run sessions/spidy-070.toml` | 24 | #7,#5,#155 |
| Q14 | Decky | `tools/session/session.py run sessions/decky.toml` | 21,22,32 | #130-#134 |
| Q15 | app window | `tools/session/session.py run sessions/app-window.toml` | 08,27,29,33 | #78,#122,#123 |
| Q16 | AppImage | `tools/session/session.py run sessions/appimage.toml` | 22,33 | #129 |

## Decisions for you

The roadmap-v2 owner decisions ([§7](plans/roadmap-v2/02-queues-and-decisions.md)); the pass ran on the defaults, so each is marked defaulted unless a ruling settled it.

1. **OD1, the Decky `main.py` exec shim:** defaulted (a 30-line shim is allowed; the ruling 40 text amendment in DECISIONS is yours).
2. **OD2, the Windows injector:** defaulted (our own `flat3d-uevr-inject`, WP-15).
3. **OD3, the SPEC viewer line:** ruled, applied here (SPEC.md: "Linux-native PipeWire→OpenXR quad viewer on WiVRn").
4. **OD4, Grace→Ready:** defaulted (unchanged; a launch in grace plays flat; follow-up issue, NP-9).
5. **OD5, `UndoRecord.launch_options_before`:** defaulted (`""`; Decky strips our word).
6. **OD6, recipe seeds location:** defaulted (`crates/engine/tests/fixtures/recipe-seeds/`, WP-26).
7. **OD7, private-name policy:** defaulted (docs scrubbed, DECISIONS untouched and allow-listed; the allow-list shrunk here).
8. **OD8, the `pin.sh --all-tbd` downloads and the AC7 manual prereqs:** defaulted (approved; runs as Q0 and Q8).
9. **REA (ruling 22).** Approved in principle; installed but not registered. Registering it (`rea setup`) changes Claude Code's config permanently, so it waits for your yes. Without it, Ghidra runs headless directly.
10. **AER (ruling 3): ruled.** Ruling 44 (2026-11-11) amended ruling 3: alternate-eye rendering counts as true stereo per game, only where no two-real-views route exists, at 30 fps per eye (Alan Wake 2's planned route).
11. **Spidy's author: closed.** Not contacted (ruling 49, 2026-11-12: "We're not going to hear back from Spidys author."). A licence is not a blocker for using Spidy's code here (ruling 50).
12. **Library drives.** ACE COMBAT 7 (A1, #40) and Spider-Man Remastered (Step 0, #5) need their library drive mounted or a fresh install.

Issue housekeeping (§6) is not listed here: `tools/pm/issues_report.py` reports it.

## Not in this pass

IDs from [§7](plans/roadmap-v2/02-queues-and-decisions.md#not-in-this-pass); never renumbered or reused, and a closed item is struck through, not deleted.

- **NP-1.** #27b port route (`crates/engine/src/injectors/port.rs` stays a stub): needs #22.
- **NP-2.** #18-#23 port steps: need RE results (Q12).
- **NP-3.** #29, #36, #47-#49 real recipes: locked tests land only at device works-now (Q7-Q11).
- **NP-4.** #34 Z2b: only if #32 fails.
- **NP-5.** #9 and after-1.0 #4, #8, #11-#14.
- **NP-6.** Katanga probe / viewer option (a): the Linux viewer was chosen.
- **NP-7.** Viewer status in `LinkSnapshot`: it would change locked snapshot JSON.
- **NP-8.** Unifying `flat_reason`: locked rows and link-view tests.
- **NP-9.** Grace→Ready change: OD4.
- **NP-10.** #37 closure: needs the analysed exe pair. The column ships as "not yet found".
- **NP-11.** Kaon .NET route: fallback only.
- **NP-12.** CI Windows link: SDK licence, owner-only (Q2).
- **NP-13.** Any real download: Q0.
- **NP-14.** #17 tracker and #10 parent: stay open.
