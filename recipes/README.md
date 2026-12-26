# Recipes

One file per game, with `name` plus the eight stereo keys and an optional exact `route` key (`docs/notes/DECISIONS.md`, "Recipe keys", ruling 74). This folder holds the six 1.0 games' recipes (SPEC), versioned with the code and read by the Rust engine (`crates/engine/src/recipes.rs`). The file format is set by the recipes issue. For 1.0 the engine needs Spider-Man 2's recipe (SPEC M12); the owner's per-game notes elsewhere stay notes.

## Format

One file per game, named `<appid>-<slug>.recipe`: the Steam appid, a dash, then a short name, for example `2651280-spider-man-2.recipe`. Ruling 55 (2026-11-17) adds store keys (`steam:<appid>`, `epic:<app name>`) so a non-Steam game such as Alan Wake 2 can have a recipe: Steam recipes keep `<appid>-<slug>.recipe` (no `store-key` line needed; if one is present it must equal `steam:<appid>`), and a recipe from another store is named `<store>-<slug>.recipe` (e.g. `epic-alan-wake-2.recipe`) and must carry a `store-key: <store>:<id>` line whose store matches the file-name prefix. The loader reads every `.recipe` file in this folder and ignores other files, this README included.

Each line is one `key: value` pair, split at the first `:`. A line starting with `#` is a comment, and blank lines are skipped. One pair of double quotes around a value is dropped, so `"yes"` and `yes` are the same.

A recipe may also set the live depth slider's bounds with the optional core keys `depth-min` (default `0`), `depth-max` (default `100`), and `depth-default` (a value between the two; `depth-min` by default). Depth is a whole number where `0` is flat; the faces show this slider while the game runs on its stereo route (`SPEC.md` M41, ruling 79).

Every file must give `name` and the eight stereo keys: `stereo-status`, `stereo-route`, `stereo-engine`, `stereo-api`, `stereo-mod`, `stereo-free`, `stereo-safe` and `stereo-checked`. When an engine route exists for the game (`uevr`, `geo11`, `aw2`, `sm2vr-sbs`, `decima`, `glacier`, `ac7-sbs`), the file also carries `route: <id>` naming that exact registered route id (ruling 74); `stereo-route` is human-facing description only and is never read to choose a route. A recipe with no `route` key loads cleanly and always runs flat; a recipe with an unknown `route` id fails at load. Their allowed values are listed in `docs/notes/DECISIONS.md` ("Recipe keys"). Any other key is a route setting, validated against the chosen route's `RouteHandler`.

A complete example:

```text
# Marvel's Spider-Man 2
name: Marvel's Spider-Man 2
route: sm2vr-sbs
stereo-status: build
stereo-route: build: fork of sm2vr, full sbs 3840x1080
stereo-engine: custom
stereo-api: dx12
stereo-mod: https://github.com/howesjamie5-code/SM2VR
stereo-free: "yes"
stereo-safe: "yes"
stereo-checked: 2026-12-13
```

## Route settings

A recipe's other keys are its route's settings, checked by `check_route_settings` in `crates/engine/src/recipes.rs` through each route module's `RouteHandler` (`#434`). A `route: uevr` recipe must give `uevr-exe`; a `route: geo11` recipe must give `geo11-fix` and `geo11-exe`. Any key not in the route's allowed list (or any route setting when `route` is omitted) is refused.

<!-- BEGIN GENERATED -->
| Route | Key | Allowed values |
|---|---|---|
| uevr | `uevr-exe` | any non-empty text (required) |
| uevr | `uevr-rendering` | `native` or `synced` |
| uevr | `uevr-2d-screen` | `yes` or `no` |
| uevr | `uevr-native-stereo-fix` | `yes` or `no` |
| uevr | `uevr-delay` | a whole number from 0 to 120 |
| uevr | `uevr-profile` | a pin key: lowercase letters, digits and `-` |
| geo11 | `geo11-fix` | a pin key: lowercase letters, digits and `-` (required) |
| geo11 | `geo11-exe` | any non-empty text (required) |
| geo11 | `geo11-layout` | `sbs`, `tab`, `sbs_reversed` or `tab_reversed` |
| geo11 | `geo11-separation` | a whole number from 0 to 100 |
| geo11 | `geo11-convergence` | a number above 0 |
| geo11 | `geo11-d3dx` | `key=value` pairs separated by `;` |
| geo11 | `geo11-remove-first` | relative paths separated by `;` (no `..`, no leading `/`) |
| sm2vr-sbs | `sm2-ipd-mm` | a number from 40.0 to 85.0 (optional, default 64.0) |
| sm2vr-sbs | `sm2-convergence-m` | a number from 0.5 to 20.0 (optional, default 2.5) |
| decima | `decima-ipd-mm` | a number from `40.0` to `85.0` (optional, default `84.0`) |
| decima | `decima-convergence-m` | a number from `0.5` to `25.0` (optional, default `3.5`) |
| decima | `decima-stereo-mode` | `dual` (optional, default `dual`; `aer` is retired by ruling 78) |
| glacier | `glacier-exe-dir` | a relative subfolder without `..` or leading `/` (optional, default `Retail`) |
| glacier | `glacier-ipd-mm` | a number from `40.0` to `85.0` (optional, default `64.0`) |
| glacier | `glacier-checked-build` | non-empty digits string (optional, e.g. `26430236`) |
| glacier | `glacier-offline` | `yes` or `no` (optional, default `yes`, ruling 7) |
| ac7-sbs | `ac7-ipd-mm` | a number from `40.0` to `85.0` (optional, default `64.0`) |
| ac7-sbs | `ac7-convergence-m` | a number from `1.0` to `500.0` (optional, default `10.0`) |
| ac7-sbs | `ac7-world-scale` | a number from `0.5` to `20.0` (optional, default `4.0`) |
| ac7-sbs | `ac7-fov-deg` | a number from `60.0` to `120.0` (optional, default `90.0`) |

The `aw2` route takes no route-specific keys.
<!-- END GENERATED -->
