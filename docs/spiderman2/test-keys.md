# Spider-Man 2: keys for device tests

How to drive the game from the desktop during a 3D test. The game runs under XWayland. Send keys with `xdotool` to its window: activate the window, then `keydown`, wait about 0.2 s, `keyup`. Key presses sent through `ydotool` (uinput) do not reach the game. `tools/sm2-map-repro.sh` has a `press` helper that does this.

Before each run, check the glasses: `kscreen-doctor -o` must list an output with `Geometry: 0,0 3840x1080`. The glasses sleep or drop out of SBS between runs.

## Mod keys

| Key | Action |
|---|---|
| F8 (gamepad Back+LB) | Cycle auto -> force-2D -> force-3D -> auto. Force-3D overrides auto-2D (map camera, opening). Use it to compare any screen in 2D and 3D. |
| F9, or `touch ~/.local/state/flat3d/probe.trigger` | GPU readback probe: BMPs of the eyes, the UI target, the backbuffer and the mono frame, written next to the log. |

## Game keys used in tests (default bindings)

| Key | Screen it reaches |
|---|---|
| Return | Main menu: Continue, which loads the last save (about 60–75 s) |
| Tab | World map (FNSM app menu); Q / E switch tabs: Map, Suits, Suit Tech, Gadgets, Skills, Abilities, Missions, Collections, Moves List |
| M | FNSM phone app (missions list, switch Spider-Man). Does nothing while some mission prompts are up |
| Escape | Close a menu; pause menu from gameplay |
| V | Scan / show objective |
| R | Equip camera |
| P | Photo mode |
| W A S D | Move; Left Shift held to swing or parkour, Space to jump |
| Left click / F / E | Melee / Web-Strike / web shooter (combat HUD) |
| 1 / 2 | Heal / finisher (Focus bar, health bar HUD) |

## What each screen shows in 3D (December 2026)

| Screen | 3D result |
|---|---|
| Main menu | OK |
| Gameplay HUD | Minimap, prompts, reticle present, colours match 2D (since the eye sRGB overlay fix) |
| World map (Tab) | Shown in 2D on purpose while the map camera is up; in force-3D the UI is right but the map ground is white (the map's tint pass reaches only the main view) |
| App tabs (Moves List and others) | OK |
| Phone (M) | Present, laid out right, colours match 2D (since the eye sRGB overlay fix) |
| Combat health bar | Not checked yet |
