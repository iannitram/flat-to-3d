# Device log

Append-only. One entry per device test or change: the time, what changed, the state, the result with numbers, the evidence, and how to undo it.

## 2026-12-06 5:02pm to 5:20pm: X0, the glasses in Desktop Mode (#427)

**State:** the Strix Halo computer, SteamOS, Desktop Mode (KDE on Wayland). Xreal One Pro on USB-C. Nothing of Flat to 3D was running; everything below was read from `/sys/class/drm` and KDE, and nothing was changed on the machine.

| What | Result |
|---|---|
| Connector | `card0-DP-1` |
| EDID identity, both modes | vendor `MRG`, product `0x4100`, name `XREAL One Pro`, 128 bytes, no extension block. **The ids are the same in normal mode and 3D mode; only the timings differ.** |
| Normal mode | three modes, all 1920x1080: 60, 90 and 120 Hz |
| 3D mode (Full SBS), switched in the glasses' menu | one mode: 3840x1080 at 60.00 Hz (297 MHz pixel clock) |
| The switch | the connector read `disconnected` for 1.87 s, then came back with the new mode list |
| KDE after the switch | picked 3840x1080 at 60 Hz by itself, no setting needed |
| Test picture, each eye | the left half reaches only the left eye and the right half only the right eye (owner, one eye closed at a time) |
| Test picture, depth | three squares at -24, 0 and +24 pixels of disparity read as near, screen and far, in the right order (owner) |
| Anchor, size, distance in 3D mode | all work (owner) |

**What it means for the engine (X2, #431):** the three states can be told from the connector alone, with no service and no root: no `XREAL One Pro` display connected; connected with 1920x1080 modes (normal); connected with a 3840x1080 mode (3D). The product id cannot tell normal from 3D; the mode list can. A 3D picture is 60 Hz, so 30 real frames with 2x frame generation fills it exactly.

**A trap found:** KDE gives X11 programs a 1.25 scale on this display (X sees it as 4800x1350). A first test picture drawn at 3840x1080 covered only 80% of the screen, so the halves did not line up and looked doubled. Anything of ours that draws through X11 on the desktop must account for it; a game under gamescope is not affected the same way and is still to be checked.

**Evidence:** `docs/notes/evidence/2026-12-06-glasses/`: both EDIDs as hex, both mode lists, KDE's output listing for each mode, the connector log of the switch (`mode-change.txt`, epoch seconds), and the test picture script (`sbs_picture.py <seconds>`).

**Not done (still owed on #427):** Game Mode. Whether gamescope picks 3840x1080 by itself, what it does during the 1.87 s drop, and the same test picture there.

**Undo:** nothing to undo. The glasses return to normal mode from their own menu or after a restart.

## 2026-12-14: X0/X5 host, packaging, install, and 3D-mode detection (#427, #315, #129, #134)

**State:** SteamOS Desktop Mode (KDE on Wayland), Xreal One Pro on USB-C (`card0-DP-1`).

| What | Result |
|---|---|
| `packaging/build-appimage.sh` | exit 0 (`dist/Flat_to_3D-x86_64.AppImage`, `8.7M`) |
| `packaging/build-decky.sh` | exit 0 (`dist/flat-to-3d.zip`, `1.4M`) |
| `flat3d-inject install` | exit 0; installed `flat3d-inject`, `flat3d-run`, `recipes/*.recipe`, `displays/xreal-one-pro.display`, `systems/steamos-strix-halo.system` into `$HOME/.local/{bin,share/flat3d}` |
| `flat3d-inject doctor --json` | exit 0 (`"ok": true`); all checks green (`glasses`, `displays`: `1 display profile (Xreal One Pro)`, `wrapper`, `steam`, `pins`, `injector`, `system`: `SteamOS on Strix Halo`) |
| `flat3d-inject status --json` (normal mode) | exit 0 (`"glasses": "normal"`, `Xreal One Pro connected on card0-DP-1 in normal mode (1920x1080)`) |
| `flat3d-inject status --json` (Full SBS 3D mode) | exit 0 (`"glasses": "3d"`, `Xreal One Pro connected on card0-DP-1 in 3D mode (3840x1080 @ 60 Hz)`) |

**Not done (deferred):** Game Mode `gamescope` 3840x1080 hotplug check (#427) and Decky QAM UI load in Game Mode (#134).

**Undo:** `flat3d-inject uninstall` removes `$HOME/.local/bin/{flat3d-inject,flat3d-run}` and the manifest-tracked files under `$HOME/.local/share/flat3d`.
