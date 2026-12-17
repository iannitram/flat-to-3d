# ACNH-Universal: hook-point map (#491)

Hook-point research and verified two-view stereo architecture for Animal Crossing: New Horizons running on `ACNH-Universal` (recompiled native Linux port; implemented in `iannitram/ACNH-Universal#865`). Two real views per presented frame (left eye, right eye); no alternate-eye rendering (ruling 78).

| Item | Value |
|---|---|
| Target | `ACNH-Universal` (`games/acnh/`, `runtime/src/nvn/`), `video.stereo = sbs` (`3840x1080`) |
| Guest versions | 3.0.3 first, then 3.0.2 (`main+` offsets; code at or after `0x31c3b50` is `0x10` lower in 3.0.2; code below `0x31c3b50` and all `.data` offsets match) |
| Implementation | `games/acnh/stereo.cpp`, `runtime/src/nvn/nvn_stereo.h`, `runtime/src/nvn/nvn_stereo.cpp`, `runtime/src/nvn/nvn_cmd.cpp`, `runtime/src/nvn/nvn_image.cpp`, `runtime/src/nvn/nvn_replay.cpp`, `runtime/src/nvn/nvn_vk.cpp`, `runtime/src/nvn/nvn_present.cpp` |

**How confirmed:** Static inspection of `ACNH-Universal` runtime/game sources and the 3.0.3 guest analysis binary (`main.bin`), followed by live probe runs (`probe/acnh-layer-jobs`, probes 1–14) and the clean stereo feature (`feat/stereo-sbs-864` / `ACNH-Universal#865`) verified at 30 fps on Xreal One Pro glasses (`3840x1080` Full-SBS).

## 1. World render pass entry point (`agl::lyr::Renderer`)

| Hook / Symbol | Role | Guest `main+` (3.0.3 / 3.0.2) or Source | How confirmed |
|---|---|---|---|
| `agl::lyr::Renderer` singleton | Holds `+0x20` layer count, `+0x28` `layers[]` (`layers[0]` = `c3D_Main`), `+0x194` MT mode byte (`1` in all live frames) | `data 0x59e9268` (GOT `0x4abdb78`); `games/acnh/types/agl.h` | Static GOT/struct check + live probe 1 |
| `Renderer::draw` | Submits pre-recorded MT lists (`0x386e400`) when `R+0x194 == 1` | `0x3871d24` / `0x3871d14` | Static call check + live probe 1 |
| Record scheduler (MT) | Queues layer/display draw jobs once per present from `PostCalc` (`0x3a01520`) | `0x38715a0` / `0x3871590` | Static `ldrb [x0,#404]` check + live probe 1 |
| Draw job dispatcher & `run_job` | Runs queued jobs via `blr x8` (`0x3872bcc` -> `0x3872bd0`). `job+0x18` = type (`0`: `0x386d4d0`, `1`: `0x386d190`, `2`/`3`: frame begin/end, `4`: `0x386d9d0`), `job+0x20` = `Layer*` | `0x386e9f0` / `0x386e9e0` (`games/acnh/stereo.cpp`) | Static vtable/jump-table decode + live probe 2 & 4 (`run_job` runs `c3D_Main` type-0 a second time per frame cleanly) |
| `c3D_Main` 11 render steps | `0 CalcView`, `1 CalcGPU` (type 4), `2` shadow/bind, `3 Opa(Debug)`, `4 Opa`, `5 Xlu`, `6 Xlu(Debug)`, `7 PostEffect`, `8 DebugInfo`, `9 FinalImage`, `10 Text(Debug)` | `games/acnh/stereo.cpp` (`kFinalSteps = 9`) | Live probe 5 step-delegate inspection |

- Calling `run_job(c, job)` (`0x386e9f0`) a second time for `c3D_Main` (`type == 0`, `job+0x20 == layers[0]`) records a second command chunk into the display list and renders eye 1 in the same frame.

## 2. Camera view & projection

| Hook / Symbol | Role | Guest `main+` (3.0.3 / 3.0.2) or Source | How confirmed |
|---|---|---|---|
| `sead::LookAtCamera::doUpdateMatrix` | Builds view `Matrix34f` at `camera+0x8` (row-0 translation at `+0x14`) from `pos` (`+0x38`), `at` (`+0x44`), `up` (`+0x50`) | `0x37e4634` / `0x37e4624` (`nvn_temporal.cpp`, `games/acnh/types/sead.h`) | Static vtable check + already hooked |
| `sead::PerspectiveProjection::doUpdateMatrix` | Builds projection (`matrix +0xc`, `tan_half +0xac`, `aspect +0xb0`, `offset +0xb4`) | `0x37e5968` / `0x37e5958` (`nvn_ultrawide.cpp`) | Static vtable check + already hooked |
| `Layer+0x78` / `Layer+0x80` | `LookAtCamera*` / `PerspectiveProjection*` read by every layer-record path | `0x386d334`, `0x386d684`, `0x386d870`, `0x386db0c` | Static `ldp` decode + live probe 2 |
| Camera view copies & `CalcGPU` rerun | The drawn view is copied in `PostCalc` into guest CPU view copies. Re-running `CalcGPU` (`type == 4`) with copies shifted by `+s`, `-s`, `0` computes exact per-eye deltas (`sm::split_eyes`) against the centre view without touching shadow cascades or previous-view history | `games/acnh/stereo.cpp` (`view_copies`, `record_right_eye`) | Live probes 3, 4, 11 + `ACNH-Universal#865` fix for shadow strobe and camera drift |
| View uniform blocks | Four 2,336-byte uniform blocks (and smaller view blocks) read from guest memory at replay (`nvn_sets.cpp`). Eye 0's left-eye bytes are inserted into eye 0's own lists (`stereo_insert_eye0_view`); eye 1's right-eye bytes bracket eye 1's binds (`Save`/`Write`/`Restore`) | `runtime/src/nvn/nvn_cmd.cpp`, `nvn_draw_state.cpp`, `nvn_stereo.h` | Live probes 11, 13 + `ACNH-Universal#865` |

## 3. Render-target & viewport setup (per-eye targets)

| Mechanism | Role | Source Location | How confirmed |
|---|---|---|---|
| Eye tagging on record | `g_record_eye = 1` around the second `run_job` tags eye-1 `CmdList`s (`CmdList::eye = 1`) | `runtime/src/nvn/nvn_cmd.cpp`, `nvn_stereo.h` | Live probe 12 + `stereo` unit test |
| Eye-1 twin `GpuImage` redirect | During eye-1 replay (`replay_eye() == 1`), `image_of` resolves screen-sized / render-target textures (`!shadow`, verified against base handle/format/size) to eye-1 twin `GpuImage`s; idle twins freed after 300 frames | `runtime/src/nvn/nvn_image.cpp`, `nvn_stereo.cpp` | Live probes 12, 14 + `ACNH-Universal#865` |
| Viewports & scissors | Unchanged (`1920x1080` per eye); each eye renders into its own full-resolution targets | `runtime/src/nvn/nvn_stereo.h` | Live probe 12 |
| Clear-on-bind filter | Keyed by `GpuImage*`, so eye-1 depth automatically receives its own first clear | `runtime/src/nvn/nvn_clears.cpp` | Static check + live probe 10 |

## 4. Per-frame state (shared vs per-eye)

| State | Problem on 2nd record / replay | Fix & Location | How confirmed |
|---|---|---|---|
| Opa draw item drawn bit (`item+0x14` bit 7) | Set by `0x38f5b30` during eye 0; when still set in eye 1, `0x38ea6a4` / `0x38ea910` disables depth write | Collect eye-0 items with bit 7 clear at `0x38f5bec` and clear bit 7 before eye 1 (`games/acnh/stereo.cpp`) | Live probe 10 |
| Shadow buffer release gate (`view+0x3c8` bit 3) | Gate bit clear in record 2 -> shadow entry `#12` (`2048x2048`) held past `0x3906a20`, aliasing post-effect targets | Force release / gate (`+sgate`) so record 2 matches record 1's buffer layout | Live probes 8, 9 |
| Shared shadow cascades & history | Re-running `CalcGPU` shifted shadow cascades and previous-view / clock words | `sm::split_eyes` keeps only exact eye-offset words (`d = (L-R)/2`) and leaves cascades/history at centre (`games/acnh/stereo.cpp`) | Live glasses test (`ACNH-Universal#865`) |
| `NATIVE60`, `nn::vfx` swap (`0x246db0`), `Renderer::calc` | Must run once per frame | Remain in `procCalc_` / `CalcView`; second `type == 0` record does not re-run them | Static check + live probes 4, 14 |
| GPU timings (`ReportCounter`) | 2x GPU time can trip 30 fps throttling | `NX_FAKE_GPU_TIME=1` hides GPU cost when needed (`nvn_draw_state.cpp`) | Static check + live probe 14 |

## 5. 2D UI pass & convergence (`nn::ui2d`, `c3D_UI`)

| Mechanism | Role | Source Location | How confirmed |
|---|---|---|---|
| Untagged 2D tail replay | `c2D_Back`, `c3D_UI`, `c2D_Main`, `c2D_Post`, and the composite into the window texture are recorded once untagged after `c3D_Main`; `nvn_replay.cpp` replays that tail once as eye 0 and once as eye 1 onto the window texture's eye-1 twin | `runtime/src/nvn/nvn_replay.cpp` | Live probes 13, 14 (menus + interiors OK, 0 px UI disparity) |
| 3D-only convergence shift | `stereo_shift_3d` applies `stereo_set_convergence` (`s * P00 / (2 * C)`) to each eye's final 3D image before the UI is drawn over it, leaving UI at screen depth | `runtime/src/nvn/nvn_stereo.cpp`, `games/acnh/stereo.cpp` | Live probe 14 |

## 6. Present path (Full-SBS composite)

| Mechanism | Role | Source Location | How confirmed |
|---|---|---|---|
| `gpu_present` & `stereo_present_source` | Composites the window texture (eye 0) on the left half and its eye-1 twin on the right half into a double-width source image, then presents via `VkImageBlit` or `present_pass_record` | `runtime/src/nvn/nvn_vk.cpp`, `nvn_present.cpp`, `nvn_stereo.cpp` | Live probes 12–14 + Xreal One Pro `3840x1080` glasses verification |

## Ruled out

- **Option A (alternate-eye rendering / AER):** Ruled out by owner and ruling 78.
- **Inline layer loop (`0x386dcf0` / `0x386dce0`):** Never reached in live play (`Renderer+0x194 == 1` MT scheduler always active).
- **Splitting a single double-wide target via `Layer+0x50` viewports:** Ruled out in favor of per-eye twin `GpuImage`s behind `image_of`, which keeps all guest viewports/scissors intact.
- **Swapping `Layer+0x78` / `Layer+0x80` pointers alone:** Misses the guest's `PostCalc` view copies and projection copies; `CalcGPU` rerun + UBO `Save`/`Write`/`Restore` handles all consumers.
- **Skipping Opa/shadow steps blindly via step-filter in eye 1:** Probe 14 showed naive step filtering caused the eye-1 list to drop at replay; keeping the full second record with the `item+0x14` and shadow-gate fixes is stable.
