# Glossary

The project's words. Rulings are in `docs/notes/DECISIONS.md`; this page only says what a word means.

| Word | Meaning |
|---|---|
| **Dimensions** | The user-facing name of the Desktop Mode companion app and Game Mode Decky plugin (ruling 80); internal binaries and paths keep their `flat3d` identifiers. |
| **the glasses** | The Xreal One Pro, worn as the display. Not "headset". |
| **3D mode** | The glasses' Full SBS setting: they take one 3840x1080 picture and show its left half to the left eye and its right half to the right eye. Switched on the glasses, from the faces' 2D/3D header toggle, or automatically by `flat3d-run` on Desktop launch (ruling 80). |
| **flat** | A game played as shipped, one view, on the glasses or the laptop screen. |
| **depth slider** | The per-game control in the faces that sets how far apart the two eyes are, 3DS style; 0 is flat (ruling 79). |
| **true stereo** | The game draws two camera views. Depth-buffer tricks do not count. |
| **two real views** | Both views drawn for every frame. |
| **alternate-eye** | One view drawn per frame, left and right in turn. Never used (ruling 78). |
| **side by side (SBS)** | One picture holding the left view in its left half and the right view in its right half. |
| **real frame** | A frame the game rendered, as opposed to one made by frame generation. |
| **route** | The way one game is made to draw true stereo and put it side by side: a VR mod, a community fix, or a hook of our own. |
| **recipe** | The data file that names a game's route and its settings. |
| **works-now** | A recipe status: the route passed its device check. Enabled by default and placed in Steam's `3D Ready` collection; `In-progress` (`build`) routes default off and get the wrapper only when opted in for testing (ruling 80). |
| **store** | Where a game was bought and is launched from: Steam, or Epic through Epic's SteamOS launcher. A recipe is keyed by store. |
| **launch decision** | The choice made when Play is pressed: 3D with the recipe's route, or flat, and why. |
| **change journal** | The record of everything Dimensions (`flat3d-inject`) changed for one game, kept so that all of it can be put back. |
| **3D switch** | The unified per-game 2D/3D setting (`works-now` on by default, `In-progress` off by default), synced two-way mid-game with the universal `F8` hotkey (ruling 80). |
| **3D Ready** | The Steam collection holding the works-now games whose 3D switch is on. |
| **the wrapper** | `flat3d-run`, placed in a game's launch options. At launch it chooses 3D or flat. |
| **the faces** | The Decky panel (Game Mode) and the desktop app (Desktop Mode). Both draw what the engine tells them. |
| **the engine** | The Rust crate and binaries behind both faces and the wrapper. |
