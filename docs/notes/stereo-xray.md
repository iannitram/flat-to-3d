# Stereo Comfort X-Ray Design Note

Design reference for the **Stereo Comfort X-Ray** analyzer in Flat to 3D, complementing [SPEC.md](../../SPEC.md) (M24, M34, M35, M41), [docs/code-map.md](../code-map.md), [displays/xreal-one-pro.display](../../displays/xreal-one-pro.display), and the standalone disparity check in [tools/stereo/disparity.py](../../tools/stereo/disparity.py).

## Overview

Stereo Comfort X-Ray inspects a `3840x1080` Full-SBS Steam screenshot (`0..1920` left eye, `1920..3840` right eye) directly inside the Rust engine (`flat3d_inject::stereo_xray`) with zero external crate dependencies. It quantifies far-plane eye divergence, HUD screen-depth alignment, eye-order swap, and left/right frame sync, then maps those measurements onto a tile heatmap and a concrete safe maximum M41 depth recommendation.

```mermaid
flowchart TD
    SteamShot["Steam screenshot (3840x1080 Full-SBS PNG/BMP/PPM)"] --> Discovery["steam::screenshots::find_latest_screenshot"]
    Discovery --> Decode["stereo_xray: decode & split L (0..1920) / R (1920..3840)"]
    Decode --> Match["Tile block-matching (disparity & L/R correlation)"]
    Match --> Classify["Classify tiles (HUD, Safe, Near Limit, Diverged, L/R Desync)"]
    Classify --> Verdict["Compute ComfortVerdict & Safe Max M41 Depth"]
    Verdict --> GlassesTab["Desktop App: Glasses tab (Heatmap / L/R Sync Map)"]
    Verdict --> GamesTab["Desktop App: Games card (Apply Safe Max Depth / Save Preset)"]
    Verdict --> DiagBundle["Desktop App: Logs diagnostics bundle ([Stereo X-Ray])"]
    Verdict --> CliXray["CLI: flat3d-inject xray (--json Response<XrayReport>)"]
    CliXray --> DeckyQam["Game Mode Decky QAM: X-Ray badge & Apply Safe Depth"]
```

## Xreal One Pro Comfort Math

From [displays/xreal-one-pro.display](../../displays/xreal-one-pro.display):

- **Full-SBS frame:** `3840x1080` @ `60 Hz` (`1920px` per eye horizontally).
- **Optical field of view:** `57°` (`field-of-view: 57`).
- **Angular pixel density:** `1920 / 57 ≈ 33.68 px/deg` (`~33.7 px/deg`).
- **Default comfort ceiling:** `1.0°` (`~33.7 px` maximum uncrossed far-plane divergence). Users can tighten or relax the ceiling (for example `0.5°` to `1.5°`) in the Glasses tab or via `--ceiling-deg` to match personal vergence comfort.

### Safe Max M41 Depth Formula

Because horizontal stereo separation scales linearly with the M41 depth slider (`0` is flat, up to the recipe's `depth-max`), when measured far-plane divergence `max_far_px` exceeds the active `ceiling_px`:

```text
safe_max_depth = floor(current_depth * (ceiling_px / max_far_px))
```

The result is clamped to `[0, depth_max]`. When `max_far_px <= ceiling_px` (or `max_far_px == 0`), the current depth is already within the comfort ceiling and requires no reduction.

## Tile Classes and Verdicts

Each textured tile across the `1920x1080` eye grid is classified into one of **5 tile classes** (`TileZone`):

| Tile class | Meaning | UI Legend |
|---|---|---|
| HUD (`hud-plane`) | Disparity near `0 px` (pinned at screen depth, matching [tools/stereo/disparity.py](../../tools/stereo/disparity.py) HUD expectations) | `HUD (0 px)` |
| Safe (`safe-depth`) | Within the comfort zone below the near-limit threshold | `Safe` |
| Near Limit (`near-limit`) | Approaching the active `ceiling_px` threshold (typically `75%–100%` of ceiling) | `Near Limit` |
| Diverged (`diverged`) | Exceeds `ceiling_px` (risks outward eye divergence / strain) | `Diverged` |
| L/R Desync (`mismatch`) | High left/right photometric mismatch (missing effect, single-eye shadow/reflection, or alternate-eye drift) | `L/R Desync` |

Aggregated tile statistics produce a single **`ComfortVerdict`**:

- **Comfortable (`comfortable`):** Far-plane disparity stays safely below the ceiling, eyes are in normal L/R order, and L/R sync is healthy.
- **Near Limit (`near-limit`):** Peak far-plane disparity sits near the comfort ceiling (`~75%–100%`) or HUD shows minor drift.
- **Diverged (`diverged`):** Far-plane disparity exceeds the comfort ceiling; lowering M41 depth to the recommended value brings divergence back under the limit.
- **Eyes Swapped (`swapped-eyes`):** Dominant signed disparity is inverted (right/left halves reversed).
- **Desynced (`desynced`):** Left and right eye halves fail to correlate (frame desync, alternate-eye drift, or non-SBS input).

## Desktop Mode Workflow

All user-facing copy and formatters live in `flat3d_inject::face::xray` (keeping `crates/app` thin per [SPEC.md](../../SPEC.md) M24 and [docs/code-map.md](../code-map.md)):

1. **Glasses tab (Stereo Comfort X-Ray card):** Click **Analyze Latest Shot** to scan Steam's newest `3840x1080` screenshot (`steam::screenshots::find_latest_screenshot`). Toggle between **Comfort Heatmap** and **L/R Sync Map**, adjust the **Comfort Ceiling**, inspect max far disparity, HUD alignment, eye order, and L/R sync percentage, and apply or save the recommendation.
2. **Games tab card trigger:** Each game card exposes an **X-Ray** button that scopes screenshot discovery to that game's Steam `appid` (`find_latest_screenshot(root, Some(appid))`). From the resulting report, the user can click **Apply Safe Max Depth** (updating the M41 live depth slider) or **Save Safe Preset** (persisting an `"X-Ray Safe"` stereo preset).
3. **Logs diagnostics bundle:** When an X-Ray report is present, `face::xray::format_diagnostics_section` appends a structured `[Stereo X-Ray]` section (source path, dimensions, verdict, comfort ceiling, disparity metrics, percentiles, and recommended depth) to the diagnostics export.

## CLI Command (`flat3d-inject xray`)

Alongside the live Rust library API (`flat3d_inject::stereo_xray`, used directly by `crates/app`), `flat3d-inject xray` exposes the analyzer for terminal, scripted, and Decky QAM workflows:

```sh
flat3d-inject xray [path] [--appid <appid>] [--ceiling-deg <deg>] [--json]
```

- **Screenshot resolution:** When `[path]` is omitted, `flat3d-inject xray` auto-discovers the newest Steam screenshot via `steam::screenshots::find_latest_screenshot`, scoped to `<appid>` when `--appid <appid>` is supplied. Passing an explicit `[path]` analyzes that PNG, BMP, or PPM file directly.
- **Comfort ceiling (`--ceiling-deg <deg>`):** Overrides the angular divergence threshold in degrees (default `1.0` deg, matching `DEFAULT_CEILING_DEG` against the active display profile's `field-of-view`).
- **Safe depth enrichment:** When `--appid <appid>` is known (either passed explicitly or inferred from a discovered Steam screenshot), the engine resolves the game's recipe depth bounds and current M41 `live_control` depth to populate `recommended_depth`.
- **Output format:** Prints a human-readable comfort summary by default, or a single-line JSON `Response<XrayReport>` envelope with `--json` (`XrayReport`, `ComfortVerdict`, and `TileZone` are re-exported from `crates/engine/src/stereo_xray/mod.rs` through `api.rs` and generated into `decky/src/types.ts`).

```sh
# Auto-discover the latest screenshot for Spider-Man 2 and emit JSON
flat3d-inject xray --appid 2651280 --json

# Analyze a specific capture with a tighter 0.8 deg ceiling
flat3d-inject xray ~/shots/spiderman2-sbs.png --appid 2651280 --ceiling-deg 0.8 --json
```

## Game Mode Decky QAM Integration

The Decky Loader Quick Access Menu plugin exposes Stereo Comfort X-Ray directly inside SteamOS Game Mode without duplicating analysis logic in TypeScript:

- **`decky/src/engine.ts` (`xray()`):** Thin wrapper invoking `flat3d-inject xray --appid <appid> --json` (forwarding optional path or `--ceiling-deg` overrides) through `decky/main.py` and returning the typed `XrayReport` generated into `decky/src/types.ts`.
- **`decky/src/panel.tsx` (per-game X-Ray verdict badge):** Each game row provides an X-Ray comfort check action that displays the returned `ComfortVerdict` badge (alongside peak far-plane disparity and HUD/sync status) in the QAM panel.
- **One-click Apply Safe Depth:** When `recommended_depth` is returned, the QAM panel offers a one-click **Apply Safe Depth** button wired to `flat3d-inject control set <appid> --depth <recommended_depth>` (`M41`), updating the live depth record immediately for the running game.
