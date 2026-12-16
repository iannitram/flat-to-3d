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
| [Resting the Primary View Causes a Delayed Crash in Global Compute Passes](rest-primary-view-delayed-srv-crash.md) | Resting the redundant primary view doubles FPS (`28.5` -> `60.0 fps`), but causes a delayed null-deref in global compute passes once transient SRV tables empty; diagnose with a VEH stack-RVA logger and guard on SRV-valid flags | `insomniac-engine`, `directx-12`, `vkd3d-proton`, `rest-primary-view-in-stereo-only`, `guard-global-compute-pass-on-srv-valid-flags`, `veh-stack-rva-crash-triage` |

---

## Quick Lookup by Symptom

- **Black opening videos / invisible boot menu / invisible pause menu / missing HUD**: [DX12 Offscreen-Eye + Coherent UI Alpha Compositing](dx12-offscreen-eye-ui-compositing.md)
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
- **Shadows strobe or effects shift only while moving; half images while walking; flat when standing still**: [Per-Eye Camera Reruns Strobe Shadows and Drop the Second Eye While Moving](per-eye-rerun-shadow-strobe-and-missing-eye.md)
- **Low FPS (~28–30 fps) from rendering 3 views per frame, or delayed crash (~700 frames in) when resting the primary view**: [Resting the Primary View Causes a Delayed Crash in Global Compute Passes](rest-primary-view-delayed-srv-crash.md)

## Quick Lookup by Engine / API

- **Insomniac Engine / DirectX 12 / `vkd3d-proton` / Coherent Gameface**: [DX12 Offscreen-Eye + Coherent UI Alpha Compositing](dx12-offscreen-eye-ui-compositing.md)

## Quick Lookup by Fix Pattern

- **`copy-view-look-id-to-eyes` + `diff-special-view-against-eye-view` + `clear-after-n-stereo-frames`**: [Offscreen Eye Views Miss a Special View's Look](offscreen-eye-view-missing-look-id.md)

- **`resource-barrier-ui-probe` + `premultiplied-alpha-sbs-blend` + `fullscreen-triangle-pso`**: [DX12 Offscreen-Eye + Coherent UI Alpha Compositing](dx12-offscreen-eye-ui-compositing.md)
- **`occlusion-query-pool-cap-hook` + `reinit-pool-pointer-match` + `dxgi-present-test-guard`**: [Offscreen Stereo Eye Flare Occlusion & Query Pool Re-init](dx12-offscreen-eye-flare-occlusion.md)
- **`getdevicecaps-physical-size-spoof` + `iat-patch-over-inline-detour` + `move-window-to-sbs-monitor` + `map-camera-auto-2d`**: [Menu UI Squashed Into the Centre Half on a 32:9 SBS Monitor](sbs-monitor-aspect-ui-layout.md)
- **`rest-primary-view-in-stereo-only` + `guard-global-compute-pass-on-srv-valid-flags` + `redirect-eye-drawn-instance-marks` + `veh-stack-rva-crash-triage`**: [Resting the Primary View Causes a Delayed Crash in Global Compute Passes](rest-primary-view-delayed-srv-crash.md)
