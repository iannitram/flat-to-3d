# Knowledge Base Wiki

Index of verified root causes, GPU debugging playbooks, and stereo-rendering fixes.

## Entries

| Entry | Summary | Key Tags |
|---|---|---|
| [DX12 Offscreen-Eye + Coherent UI Alpha Compositing](dx12-offscreen-eye-ui-compositing.md) | Isolating `1920x1080` Coherent Gameface UI & mono video render targets via `ResourceBarrier` + alpha-blending UI at `0 px` disparity over both 3D eyes | `insomniac-engine`, `directx-12`, `vkd3d-proton`, `coherent-gameface`, `resource-barrier-ui-probe`, `premultiplied-alpha-sbs-blend` |
| [Offscreen Stereo Eye Flare Occlusion & Query Pool Re-init](dx12-offscreen-eye-flare-occlusion.md) | Raising the `kind = 2` occlusion query pool cap from `256` to `4096` across both initial creation and graphics/RT rebuilds, plus `DXGI_PRESENT_TEST` guarding | `insomniac-engine`, `directx-12`, `vkd3d-proton`, `occlusion-query-pool-cap-hook`, `reinit-pool-pointer-match`, `dxgi-present-test-guard` |
| [Menu UI Squashed Into the Centre Half on a 32:9 SBS Monitor](sbs-monitor-aspect-ui-layout.md) | The game takes its UI aspect from `GetDeviceCaps(HORZSIZE/VERTSIZE)` (physical mm), so a 32:9 SBS panel squashes 16:9 menus into the centre half; spoof it through the game's IAT | `insomniac-engine`, `win32-gdi`, `getdevicecaps-physical-size-spoof`, `iat-patch-over-inline-detour` |

---

## Quick Lookup by Symptom

- **Black opening videos / invisible boot menu / invisible pause menu / missing HUD**: [DX12 Offscreen-Eye + Coherent UI Alpha Compositing](dx12-offscreen-eye-ui-compositing.md)
- **2D/3D flickering on animated or montage menus**: [DX12 Offscreen-Eye + Coherent UI Alpha Compositing](dx12-offscreen-eye-ui-compositing.md)
- **Menu halves swapped (`[RIGHT | LEFT]`) or clipped**: [DX12 Offscreen-Eye + Coherent UI Alpha Compositing](dx12-offscreen-eye-ui-compositing.md)
- **Nearby buildings/characters dedrawing out to skybox at select camera angles**: [DX12 Offscreen-Eye + Coherent UI Alpha Compositing](dx12-offscreen-eye-ui-compositing.md#related-pitfalls--guardrails)
- **Flat-vs-SBS frame flickering under `vkd3d-proton`**: [DX12 Offscreen-Eye + Coherent UI Alpha Compositing](dx12-offscreen-eye-ui-compositing.md#related-pitfalls--guardrails)
- **World light flares / coronas bleeding through geometry or blinking (especially after toggling graphics settings)**: [Offscreen Stereo Eye Flare Occlusion & Query Pool Re-init](dx12-offscreen-eye-flare-occlusion.md)
- **Skybox / hair NaN corruption on `kind = 1` offscreen views or inflated `Present()` FPS from `DXGI_PRESENT_TEST`**: [Offscreen Stereo Eye Flare Occlusion & Query Pool Re-init](dx12-offscreen-eye-flare-occlusion.md#related-pitfalls--guardrails)
- **Map / pause menu squashed into the centre half, double UI layer, missing minimap, game opening on the laptop panel, or map washed out white in 3D but blue in 2D**: [Menu UI Squashed Into the Centre Half on a 32:9 SBS Monitor](sbs-monitor-aspect-ui-layout.md)

## Quick Lookup by Engine / API

- **Insomniac Engine / DirectX 12 / `vkd3d-proton` / Coherent Gameface**: [DX12 Offscreen-Eye + Coherent UI Alpha Compositing](dx12-offscreen-eye-ui-compositing.md)

## Quick Lookup by Fix Pattern

- **`resource-barrier-ui-probe` + `premultiplied-alpha-sbs-blend` + `fullscreen-triangle-pso`**: [DX12 Offscreen-Eye + Coherent UI Alpha Compositing](dx12-offscreen-eye-ui-compositing.md)
- **`occlusion-query-pool-cap-hook` + `reinit-pool-pointer-match` + `dxgi-present-test-guard`**: [Offscreen Stereo Eye Flare Occlusion & Query Pool Re-init](dx12-offscreen-eye-flare-occlusion.md)
- **`getdevicecaps-physical-size-spoof` + `iat-patch-over-inline-detour` + `move-window-to-sbs-monitor` + `map-camera-auto-2d`**: [Menu UI Squashed Into the Centre Half on a 32:9 SBS Monitor](sbs-monitor-aspect-ui-layout.md)
