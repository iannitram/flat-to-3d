# Knowledge Base Wiki

Index of verified root causes, GPU debugging playbooks, and stereo-rendering fixes.

## Entries

| Entry | Summary | Key Tags |
|---|---|---|
| [DX12 Offscreen-Eye + Coherent UI Alpha Compositing](dx12-offscreen-eye-ui-compositing.md) | Isolating `1920x1080` Coherent Gameface UI & mono video render targets via `ResourceBarrier` + alpha-blending UI at `0 px` disparity over both 3D eyes | `insomniac-engine`, `directx-12`, `vkd3d-proton`, `coherent-gameface`, `resource-barrier-ui-probe`, `premultiplied-alpha-sbs-blend` |
| [Offscreen Stereo Eye Flare Occlusion & Query Pool Re-init](dx12-offscreen-eye-flare-occlusion.md) | Raising the `kind = 2` occlusion query pool cap from `256` to `4096` across both initial creation and graphics/RT rebuilds, plus `DXGI_PRESENT_TEST` guarding | `insomniac-engine`, `directx-12`, `vkd3d-proton`, `occlusion-query-pool-cap-hook`, `reinit-pool-pointer-match`, `dxgi-present-test-guard` |
| [Menu UI Squashed Into the Centre Half on a 32:9 SBS Monitor](sbs-monitor-aspect-ui-layout.md) | The game takes its UI aspect from `GetDeviceCaps(HORZSIZE/VERTSIZE)` (physical mm), so a 32:9 SBS panel squashes 16:9 menus into the centre half; spoof it through the game's IAT | `insomniac-engine`, `win32-gdi`, `getdevicecaps-physical-size-spoof`, `iat-patch-over-inline-detour` |
| [Offscreen Eye Views Miss a Special View's Look](offscreen-eye-view-missing-look-id.md) | A screen drawn through a special view of the game's own (Spider-Man 2's world map) carries a per-view look ID (`view+0x1e30`); offscreen eyes lack it and draw the default style. Copy it into the eyes while that view is live | `insomniac-engine`, `offscreen-view-stereo`, `copy-view-look-id-to-eyes`, `diff-special-view-against-eye-view` |
| [Borderless Game Renders One 32:9 Picture Across the SBS Display](borderless-game-sizes-to-sbs-display.md) | A borderless game sizes its swapchain and projection from the 3840x1080 display; spoof the window, monitor, display mode, DXGI output and swapchain sizes to 1920x1080, and stretch or wrap `GetBuffer` | `glacier`, `directx-12`, `dxgi`, `spoof-display-size-everywhere`, `wrap-getbuffer-for-full-res-eyes` |
| [UI Target Holds the Whole Frame and Covers the Second Eye](ui-target-covers-second-eye.md) | The engine's UI target already holds the scene (alpha 255), so laying it over the second eye hides that eye; build the HUD layer from a copy taken before the UI draws, and measure stereo instead of judging it by eye | `glacier`, `directx-12`, `before-after-ui-copy-mask`, `measure-stereo-never-eyeball` |
| [Per-Eye Camera Reruns Strobe Shadows and Drop the Second Eye While Moving](per-eye-rerun-shadow-strobe-and-missing-eye.md) | Per-eye reruns refit shared shadow cascades, and an exact-offset test fails while the camera moves; keep shared passes mono, take a symmetric offset about a centre rerun, and always record the second eye | `switch-emulated-nvn`, `vulkan`, `keep-shared-passes-mono`, `symmetric-offset-about-centre-rerun` |
| [Resting the Primary View Causes a Delayed Crash in Global Compute Passes](rest-primary-view-delayed-srv-crash.md) | Why disabling the redundant primary view outright ages out transient SRV tables and drops post-tone UI/overlays, how to triage delayed crashes via VEH stack-RVA logging, and how UI-only primary-view submission preserves 2-view FPS with full UI | `insomniac-engine`, `directx-12`, `vkd3d-proton`, `ui-only-primary-submit`, `diegetic-3d-slowmo-ui-unfilter`, `guard-global-compute-pass-on-srv-valid-flags`, `veh-stack-rva-crash-triage` |
| [Decima Dual-View SBS: Screen-Depth UI Overlay & Fixed DRS Render Scale](decima-sbs-ui-and-drs-render-scale.md) | Splitting a combined scene+UI `UiComposite` draw so UI blends at `0 px` disparity across both eyes (`u in [0.25, 0.75]` for `32:9` centered layouts), plus fixed internal `render_scale` without cross-eye temporal AA bleed | `decima`, `directx-12`, `vkd3d-proton`, `split-combined-ui-composite`, `fixed-drs-render-scale` |

---

## Quick Lookup by Symptom

- **Black opening videos / invisible boot menu / invisible pause menu / missing HUD**: [DX12 Offscreen-Eye + Coherent UI Alpha Compositing](dx12-offscreen-eye-ui-compositing.md)
- **HUD or menus appear in only one eye, double-darken one eye, or vanish when skipping the 3rd primary view**: [DX12 Offscreen-Eye + Coherent UI Alpha Compositing](dx12-offscreen-eye-ui-compositing.md#related-pitfalls--guardrails) and [Resting the Primary View Causes a Delayed Crash in Global Compute Passes](rest-primary-view-delayed-srv-crash.md#preferred-architecture-ui-only-primary-view-submission-552-555)
- **Diegetic / holographic in-world UI (phone, watch, mind-place board) disappears under UI-only primary view**: [Resting the Primary View Causes a Delayed Crash in Global Compute Passes](rest-primary-view-delayed-srv-crash.md#preferred-architecture-ui-only-primary-view-submission-552-555)
- **UI texture snapshot captures `{0, 0, 0, 0}` empty frames despite `draws > 0` (1-quad shader clear before `Present`)**: [DX12 Offscreen-Eye + Coherent UI Alpha Compositing](dx12-offscreen-eye-ui-compositing.md#related-pitfalls--guardrails)
- **Unexpected `-15` to `-20 fps` loss on Desktop Mode Wayland/Xwayland (`5760x1620` / `4800x1350` fractional-scaled swapchain + multi-tap compositor FXAA), or swapchain clipped to top-left `2/3`**: [DX12 Offscreen-Eye + Coherent UI Alpha Compositing](dx12-offscreen-eye-ui-compositing.md#related-pitfalls--guardrails)
- **2D/3D flickering on animated or montage menus**: [DX12 Offscreen-Eye + Coherent UI Alpha Compositing](dx12-offscreen-eye-ui-compositing.md)
- **Menu halves swapped (`[RIGHT | LEFT]`) or clipped**: [DX12 Offscreen-Eye + Coherent UI Alpha Compositing](dx12-offscreen-eye-ui-compositing.md)
- **Nearby buildings/characters dedrawing out to skybox at select camera angles**: [DX12 Offscreen-Eye + Coherent UI Alpha Compositing](dx12-offscreen-eye-ui-compositing.md#related-pitfalls--guardrails)
- **Flat-vs-SBS frame flickering under `vkd3d-proton`**: [DX12 Offscreen-Eye + Coherent UI Alpha Compositing](dx12-offscreen-eye-ui-compositing.md#related-pitfalls--guardrails)
- **World light flares / coronas bleeding through geometry or blinking (especially after toggling graphics settings)**: [Offscreen Stereo Eye Flare Occlusion & Query Pool Re-init](dx12-offscreen-eye-flare-occlusion.md)
- **Skybox / hair NaN corruption on `kind = 1` offscreen views or inflated `Present()` FPS from `DXGI_PRESENT_TEST`**: [Offscreen Stereo Eye Flare Occlusion & Query Pool Re-init](dx12-offscreen-eye-flare-occlusion.md#related-pitfalls--guardrails)
- **Map / pause menu squashed into the centre half, double UI layer, missing minimap, or game opening on the laptop panel**: [Menu UI Squashed Into the Centre Half on a 32:9 SBS Monitor](sbs-monitor-aspect-ui-layout.md)
- **A screen (world map, special mode) right in 2D but grey / unstyled in 3D**: [Offscreen Eye Views Miss a Special View's Look](offscreen-eye-view-missing-look-id.md)
- **Everything looks tall and thin per eye; the game ignores its 1920x1080 setting; `ResizeBuffers` loops after a swapchain spoof**: [Borderless Game Renders One 32:9 Picture Across the SBS Display](borderless-game-sizes-to-sbs-display.md)
- **Looks like clean stereo but both halves are the same eye; HUD in one eye only**: [UI Target Holds the Whole Frame and Covers the Second Eye](ui-target-covers-second-eye.md)
- **Replaying final UI pass double-squishes the SBS scene into each eye, or 16:9 HUD is squashed to 50% width inside a 32:9 swapchain**: [Decima Dual-View SBS: Screen-Depth UI Overlay & Fixed DRS Render Scale](decima-sbs-ui-and-drs-render-scale.md)
- **Shadows strobe or effects shift only while moving; half images while walking; flat when standing still**: [Per-Eye Camera Reruns Strobe Shadows and Drop the Second Eye While Moving](per-eye-rerun-shadow-strobe-and-missing-eye.md)
- **Low FPS (~28–30 fps) from rendering 3 views per frame, or delayed crash (~700 frames in) when resting the primary view**: [Resting the Primary View Causes a Delayed Crash in Global Compute Passes](rest-primary-view-delayed-srv-crash.md)

## Quick Lookup by Engine / API

- **Insomniac Engine / DirectX 12 / `vkd3d-proton` / Coherent Gameface**: [DX12 Offscreen-Eye + Coherent UI Alpha Compositing](dx12-offscreen-eye-ui-compositing.md), [Resting the Primary View Causes a Delayed Crash in Global Compute Passes](rest-primary-view-delayed-srv-crash.md), [Offscreen Stereo Eye Flare Occlusion & Query Pool Re-init](dx12-offscreen-eye-flare-occlusion.md)
- **Decima Engine / DirectX 12 / `vkd3d-proton`**: [Decima Dual-View SBS: Screen-Depth UI Overlay & Fixed DRS Render Scale](decima-sbs-ui-and-drs-render-scale.md)
- **Glacier Engine / DirectX 12 / DXGI**: [Borderless Game Renders One 32:9 Picture Across the SBS Display](borderless-game-sizes-to-sbs-display.md), [UI Target Holds the Whole Frame and Covers the Second Eye](ui-target-covers-second-eye.md)
- **Wayland / Xwayland Fractional Scaling (`5760x1620` / `4800x1350` Full-SBS)**: [DX12 Offscreen-Eye + Coherent UI Alpha Compositing](dx12-offscreen-eye-ui-compositing.md#related-pitfalls--guardrails)

## Quick Lookup by Fix Pattern

- **`ui-only-primary-submit` + `diegetic-3d-slowmo-ui-unfilter` + `redirect-eye-drawn-instance-marks`**: [Resting the Primary View Causes a Delayed Crash in Global Compute Passes](rest-primary-view-delayed-srv-crash.md#preferred-architecture-ui-only-primary-view-submission-552-555)
- **`1-quad-shader-clear-filter` + `xwayland-fractional-scale-2tap-pso` + `lock-free-barrier-state-atomics`**: [DX12 Offscreen-Eye + Coherent UI Alpha Compositing](dx12-offscreen-eye-ui-compositing.md#related-pitfalls--guardrails)
- **`split-combined-ui-composite` + `fixed-drs-render-scale`**: [Decima Dual-View SBS: Screen-Depth UI Overlay & Fixed DRS Render Scale](decima-sbs-ui-and-drs-render-scale.md)
- **`copy-view-look-id-to-eyes` + `diff-special-view-against-eye-view` + `clear-after-n-stereo-frames`**: [Offscreen Eye Views Miss a Special View's Look](offscreen-eye-view-missing-look-id.md)
- **`resource-barrier-ui-probe` + `premultiplied-alpha-sbs-blend` + `fullscreen-triangle-pso`**: [DX12 Offscreen-Eye + Coherent UI Alpha Compositing](dx12-offscreen-eye-ui-compositing.md)
- **`occlusion-query-pool-cap-hook` + `reinit-pool-pointer-match` + `dxgi-present-test-guard`**: [Offscreen Stereo Eye Flare Occlusion & Query Pool Re-init](dx12-offscreen-eye-flare-occlusion.md)
- **`getdevicecaps-physical-size-spoof` + `iat-patch-over-inline-detour` + `move-window-to-sbs-monitor` + `map-camera-auto-2d`**: [Menu UI Squashed Into the Centre Half on a 32:9 SBS Monitor](sbs-monitor-aspect-ui-layout.md)
- **`rest-primary-view-in-stereo-only` + `guard-global-compute-pass-on-srv-valid-flags` + `veh-stack-rva-crash-triage`**: [Resting the Primary View Causes a Delayed Crash in Global Compute Passes](rest-primary-view-delayed-srv-crash.md)
