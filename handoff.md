# Handoff — Death Stranding 2 (`steam:3280350`, `#530` -> `#449`)

- **Date:** 2026-12-20
- **Active branch:** `fix/ds2-530-stereo-depth` (branched off `main` `309504b`; do **not** touch `fix/sm2-532-gremlins`)
- **Target binary:** `DS2.exe` v1.10.89.0 (`image_base = 0x140000000`)
- **Note before opening PR:** Delete this `handoff.md` (and clean `/tmp/ds2-*`) before committing/pushing the PR. Keep all commits, code, issue comments, and PR text free of private details (`AGENTS.md` Rule 8; `tools/check.sh` runs `tools/docs/check.py`). Read `CLAUDE.local.md` for the private research directory containing `CODE-MAP.md` and the five `deepseek-530-sec1..5-*.md` audit reports.

---

## 1. Current State (Committed & Pushed on `fix/ds2-530-stereo-depth`)

Committed files on this branch:
- `games/death-stranding-2/include/ds2sbs/two_views.hpp`
- `games/death-stranding-2/src/two_views.cpp` (diagnostic `F5`/`F6`/`F7` scaffolding already stripped; builds with zero warnings)
- `docs/hooks/3280350-death-stranding-2.md` (updated for all 49 verified Ruling-52 sites)
- `tools/re/test_ds2_decima.py` (updated for 49 sites / 42 patches; passes)
- `handoff.md` (this file — delete before opening the final PR)

*(The staged `version.dll` in the DS2 Steam folder already matches this working tree; `DS2.exe` is cleanly stopped.)*

### Four Bugs Already Fixed & Verified Live (`32.1–38.5 real fps`, Full-SBS `3840x1080 @ 60 Hz`, zero AER)
1. **Bug 1 — Zero stereo depth / View 0 -> View 1 clone (`SOLVED LIVE`):**
   - Added Ruling-52 unique `FinalTonemap` hook (`RVA 0x2513bb0`, 19-byte prologue `48 8B C4 53 48 81 EC 70 02 00 00 C5 7A 2C 91 D4 09 00 00`).
   - `HookFinalTonemap(this, size_opt, view_rec, unused, cb_1a0)` zeroes `cb_1a0 + 0x38` (`{0.0f, 0.0f}`, 8 bytes) whenever `view_rec`'s `rect.x0 > 0` (`+0x200`). Previously `cb+0x38 = -1.0f` caused the tonemap shader to subtract `rect.x0` and sample View 0's `[0..half)` pixels 1:1.
   - Live disparity verified: `far_dx = +16..+18 px`, `near_dx = -4..-6 px` (matching `+16.4 px` infinity theory for `IPD=64 mm`, `convergence=5.0 m`), UI HUD overlay disparity `~0 px`.
2. **Bug 2 — `SplitSideBySide` `& ~7` `-16 px` constant shift (`SOLVED LIVE`):**
   - Changed `SplitSideBySide` (`two_views.hpp`) to `half = (full.x1 - full.x0) / 2` (removed `& ~7`), so odd multiples of 8 (`968 -> 484 / 484`) never shift the eye seam off `x = 1920`.
3. **View-1 Bright Orange Ground Blowout (`SOLVED LIVE`):**
   - `GBufferFinalizeNoFallthrough` (`RVA 0x26021a7`, pattern `80 3D ?? ?? ?? ?? 00 75 0E 4C 8B C6 48 8B D3 49 8B CE`, offset `7`: `75 0E -> EB 0E`) prevents View 1 from falling through after `0x24ff9d0`+`0x24ffcb0` into `(0,0)`-origin `0x24ffff0`.
   - `GBufferDownscaleFullWidth` (`RVA 0x24fd912`, pattern `41 8B 81 08 02 00 00 48 8B FA 41 2B 81 00 02 00 00 48 8B D9`, offset `10`: `41 2B 81 00 02 00 00 -> 90 90 90 90 90 90 90`) NOPs `sub eax, [r9+0x200]` in `0x24fd8f0` so half-res GBuffer downscale dispatches `[0..x1/2)` instead of `[0..w/2)` at `(0,0)`.
   - **Warning:** Never disable `GBufferFinalizeFull` (`0x2601fa1`) while `GBufferFinalizeNoFallthrough` (`0x26021a7`) is active — skipping both paths crashes on two-view entry.
4. **View-1 Black L-Shaped Frame (`x_RT=990, y_RT=574` at `scale=0.60`) (`SOLVED LIVE`):**
   - Moved `ForceAntiAliasingOff(static_cast<std::uint8_t*>(rs));` in `HookSourceSet` (`src/two_views.cpp`) **above** `if (g_single_view_frames < two_views::kWarmupFrames)` so `aa_mode=0`, `drs_on=0`, and `render_scale=0.60` (`full=1152x648`) apply from Frame 0 instead of Frame 300, preventing warmup DRS ramp borders (`968x544`, `1056x592`) from freezing into persistent buffers.

---

## 2. Exact Place to Pick Up — Step 1: Fix View-1 Distant Volumetric-Fog Origin Bug

### Symptom Remaining
In the Frame-0 verified capture (`full=1152x648`, `Left=[0..576)`, `Right=[576..1152)`):
- Foreground/midground terrain, Sam, rain streaks, HUD, and distant cliff rock geometry all render with true stereo depth (`32–36+ real fps`) and **no** L-shaped border.
- Beyond the mid-ground hillside ridge (`y = 0..216`), **distant volumetric fog inscattering** drops out on View 1 (`L mean RGB = (6.2, 21.8, 30.0)` vs `R mean RGB = (4.2, 14.2, 22.0)`), cutting off right after a vertical frustum boundary near the left margin of View 1 (`~70 px` into the right eye).

### Confirmed Root Cause (Section 5 Audit + `0x211fe80` Disassembly)
- `RVA 0x211fe80` (`void* BuildPixelToWorldUnprojectMatrix(void* out_mat_rcx, const ViewRect* rect_rdx, void* r8, const float* tmp_proj_r9)`) expects **absolute corners `{x0, y0, x1, y1}`** in `rect_rdx`:
  - Computes `W = float(rdx->x1 - rdx->x0)` (`0x211fed6..0x211fede`), `H = float(rdx->y1 - rdx->y0)` (`0x211ff04..0x211ff0c`), bias `-x0 / W` & `-y0 / H`, scale `2 / W` & `2 / H`, and multiplies by `Inverse(ViewProj)` (`0x00d3390`).
  - Ground-truth callers (`LightCompose2` `0x255c173`, `TAA` `0x2579e51`, `ApplyColorize` `0x258da87`, `LightCompose1` `0x2598bf5`, `View CB` `0x25f1e47`/`0x25f1ea5`/`0x25f1f13`) all pass `{x0, y0, x1, y1} >> shift`.
- **`volumetric_fog` (`RVA 0x25f6490`) drops `rect.x0/y0` at both `0x211fe80` call sites:**
  1. **Site A (`0x25f90ee..0x25f9142`, return RVA `0x25f9147`):** subtracts `[r14+0x200]` / `[r14+0x204]`, shifts by `cl = ([0x14a1a1e9c] != 0)`, zeroes `[rsp+0x90..0x94]` (`0x25f911d`), and passes `{0, 0, (x1-x0)>>cl, (y1-y0)>>cl}` to `0x211fe80`.
  2. **Site B (`0x25f85d5..0x25f861e`, return RVA `0x25f8623`):** zeroes `[rsp+0x90..0x94]` (`0x25f85d5`) and passes `{0, 0, scaled_w, scaled_h}` to `0x211fe80`.
  - Passing `{0, 0, 576, 648}` for View 1 maps View 1 pixel coordinates `px in [576..1152)` to `ndc_x in [+1.0 .. +3.0]` — outside View 1's froxel frustum!

### Ready-to-Implement Ruling-52 Hook (Already Verified `count == 1` in `.text`)
No inline-assembly code cave is needed. Hook `0x211fe80` directly as a standard C++ trampoline in `two_views.hpp` / `two_views.cpp` (just like `FinalTonemap`):

1. **Verified unique 26-byte instruction-aligned prologue for `PixelToWorldUnproject` (`RVA 0x211fe80`, `count == 1` in `.text`, zero RIP-relative operands):**
   ```cpp
   {"PixelToWorldUnproject", SiteKind::Hook,
    "48 8B C4 48 89 58 08 48 89 78 10 55 48 8D A8 18 FF FF FF 48 81 EC E0 01 00 00", 0,
    "48 8B C4 48 89 58 08 48 89 78 10 55 48 8D A8 18 FF FF FF 48 81 EC E0 01 00 00", ""},
   ```
   *(Note: 15-byte prefix has `count == 3`; use the full 26-byte prologue above so `count == 1`.)*
2. **Verified unique call-site patterns (`SiteKind::Function` or `CodeRef`) if matching `_ReturnAddress()` without hardcoded RVAs:**
   - `VolFogUnprojectSiteA` (`count == 1` at `0x25f911d`, return address is `at + 42` = `0x25f9147`):
     `"4C 89 A4 24 90 00 00 00 E8 ?? ?? ?? ?? 4C 8D 8C 24 50 01 00 00 48 8D 94 24 90 00 00 00 48 8D 8C 24 20 02 00 00 E8"`
   - `VolFogUnprojectSiteB` (`count == 1` at `0x25f85f3`, return address is `at + 48` = `0x25f8623`):
     `"89 BC 24 98 00 00 00 89 84 24 9C 00 00 00 E8 ?? ?? ?? ?? 4C 8D 8C 24 50 01 00 00 48 8D 94 24 90 00 00 00 48 8D 8C 24 20 02 00 00 E8"`
3. **Thread-safe eye identification on worker threads (CRITICAL):**
   - `volumetric_fog` (`0x25f6490`) runs as a job on worker threads, so do **not** use a global "current view index"!
   - Right before calling `0x211fe80(out_mat, rect, r8, tmp_proj)`, every caller runs `0x211fc40(&[view+0x470], tmp_proj, [view+0x8c0])`.
   - At `0x211fc6a`, `0x211fc40` copies `DWORD [rcx+0x20]` (`view + 0x470 + 0x20`, the asymmetric stereo frustum `m[2][0]` term, which differs in sign/value between Left Eye `g_records[0]` and Right Eye `g_records[1]`) verbatim into `DWORD [tmp_proj + 0x10]`!
   - Therefore, inside `HookPixelToWorldUnproject(void* out_mat, const ViewRect* rect, void* r8, const void* tmp_proj)`:
     - Check `g_active.load()` and `_ReturnAddress()` == `g_volfog_ret_a` or `g_volfog_ret_b` (and `rect != nullptr && rect->x0 == 0 && rect->y0 == 0 && tmp_proj != nullptr`).
     - Match `*(const std::uint32_t*)(static_cast<const std::uint8_t*>(tmp_proj) + 0x10)` against `*(const std::uint32_t*)(g_records[1] + 0x470 + 0x20)` (and `g_records[0] + 0x470 + 0x20`)!
     - When it matches `g_records[i]` whose `vr.x0 > 0`: compute scale/shift from `(vr.x1 - vr.x0)` vs `rect->x1` (e.g. if `rect->x1 == vr.x1 - vr.x0`, offset is `vr.x0`; if `rect->x1 == (vr.x1 - vr.x0) >> 1`, offset is `vr.x0 >> 1`; or general integer scale `x0_scaled = (vr.x0 * rect->x1) / (vr.x1 - vr.x0)`), construct `ViewRect fixed{x0_scaled, y0_scaled, x0_scaled + rect->x1, y0_scaled + rect->y1}`, and pass `&fixed` to `g_orig_pixel_to_world(out_mat, &fixed, r8, tmp_proj)`.
   - *(Bonus diagnostic if needed)*: Also log once if any of the other `(0,0)`-origin `0x211fe80` callers (`0x224d83f`, `0x2407b7b`, `0x2407de7`, `0x24fd7cc`, `0x25165af`, `0x25172a6`, `0x2659cd6`) fire during `dual=1` with `tmp_proj+0x10 == g_records[1]+0x490`! (Wait: remember to test whether `volumetric_fog`'s shader passes `SV_Position` `[576..1152)` vs `SV_DispatchThreadID` `[0..576)` into one of `Site A` vs `Site B` — testing `Site A + Site B`, or `Site A` vs `Site B` individually if one is compute `[0..w)` and the other is pixel `[x0..x1)`, will make distant fog match View 0 100%!)

---

## 3. Step 2: Build, Boot, & Verify Live on Device

1. **Cross-build inside the build container (`$FLAT3D_BUILD_BOX`, check `distrobox list` if unset):**
   ```bash
   distrobox enter "${FLAT3D_BUILD_BOX}" -- bash tools/build-win.sh --ds2
   cp dist/games/death-stranding-2/version.dll "$HOME/.local/share/Steam/steamapps/common/DEATH STRANDING 2 - ON THE BEACH/version.dll"
   ```
2. **Launch DS2 under Proton 11.0:**
   ```bash
   cd "$HOME/.local/share/Steam/steamapps/common/DEATH STRANDING 2 - ON THE BEACH" && rm -f flat3d-ds2.log && STEAM_COMPAT_DATA_PATH="$HOME/.local/share/Steam/steamapps/compatdata/3280350" STEAM_COMPAT_CLIENT_INSTALL_PATH="$HOME/.local/share/Steam" SteamAppId=3280350 WINEDLLOVERRIDES="version=n,b" "$HOME/.local/share/Steam/steamapps/common/Proton 11.0/proton" run "./DS2.exe" > /tmp/ds2-proton.log 2>&1
   ```
   - Wait ~32s for title screen, send `Return` (`xdotool key --window "$wid" --delay 150 Return`) to hit `Continue`, wait ~18s for `dual=1` gameplay, capture via `spectacle -b -n -o /tmp/ds2-verify.png`, and stop cleanly with `pkill -x DS2.exe` (never `pkill -f DS2.exe`).
3. **Verify screenshot & log (`flat3d-ds2.log`):**
   - Crop `(0, 0, 7680, 2160)` -> resize `(3840, 1080)` (top monitor is the `3840x1080` glasses display at 2x desktop scale).
   - Check `y = 0..216` mean RGB on Left `[0..1920)` vs Right `[1920..3840)` — both eyes' distant mountain volumetric fog and brightness should now match!
   - Confirm `far_dx > 0` (`~+16..+18 px`), `near_dx < far_dx`, UI disparity `~0 px`, and real FPS `>= 30.0` (Ruling 66).

---

## 4. Step 3: Docs, Tests, & PR Gate

1. **Ensure zero compiler warnings** in `distrobox enter "${FLAT3D_BUILD_BOX}" -- bash tools/build-win.sh --ds2`.
2. **Evaluate Bug 3 (`ds2_aa_off=0` note in `#530`):**
   - Default `ds2_aa_off=1` + `render_scale=0.60` already delivers `32.5–38.5 real fps` with zero temporal throbbing and zero shared-history seam bleed. Decide whether to also wire optional `g_prev_cam_snap[2][0x90]` + `NdcJitter` (`0x263e910`, verified unique pattern `48 89 5C 24 10 57 48 81 EC F0 00 00 00 C5 F8 10 02 C5 F8 59 D0 C5 E8 C6 CA 55`) when `ds2_aa_off=0`, or document `ds2_aa_off=1` as the supported two-view path on `#530`.
3. **Update repo docs & tests for the new `PixelToWorldUnproject` site(s):**
   - `docs/hooks/3280350-death-stranding-2.md`: add `PixelToWorldUnproject` (and `VolFogUnprojectSite*` if used) to the Two real views table (49 sites are already documented).
   - `tools/re/test_ds2_decima.py`: bump `len(sites)` from `49` to match the added site(s) and assert `kinds["PixelToWorldUnproject"] == "Hook"`.
   - Update private `CODE-MAP.md` (path in `CLAUDE.local.md`) and post final verification metrics on `#530`.
4. **Remove temporary files & run full gate:**
   - Delete `handoff.md` and `/tmp/ds2-*`.
   - Run `bash tools/check.sh` on the host (must exit `0`, including `tools/docs/check.py` private-detail scan).
5. **Commit & open PR (`AGENTS.md` Rules 3–8):**
   - Commit as the no-reply git identity, zero private details.
   - State explicitly in the PR body that `tools/build-win.sh --ds2` ran inside the build container and `tools/check.sh` ran on the host.
   - Include `## Verified` (exact commands + exit statuses + live Full-SBS metrics) and `## Not verified`, proper labels (`by:<machine>`, `model:<model>`), and `Closes #530` (or `Refs #530 (code half)` if a separate glasses session row remains before `#449`).
