# Knowledge Base Wiki

Index of verified root causes, GPU debugging playbooks, and stereo-rendering fixes.

## Entries

| Entry | Summary | Key Tags |
|---|---|---|
| [DX12 Offscreen-Eye + Coherent UI Alpha Compositing](dx12-offscreen-eye-ui-compositing.md) | Isolating `1920x1080` Coherent Gameface UI & mono video render targets via `ResourceBarrier` + alpha-blending UI at `0 px` disparity over both 3D eyes | `insomniac-engine`, `directx-12`, `vkd3d-proton`, `coherent-gameface`, `resource-barrier-ui-probe`, `premultiplied-alpha-sbs-blend` |

---

## Quick Lookup by Symptom

- **Black opening videos / invisible boot menu / invisible pause menu / missing HUD**: [DX12 Offscreen-Eye + Coherent UI Alpha Compositing](dx12-offscreen-eye-ui-compositing.md)
- **2D/3D flickering on animated or montage menus**: [DX12 Offscreen-Eye + Coherent UI Alpha Compositing](dx12-offscreen-eye-ui-compositing.md)
- **Menu halves swapped (`[RIGHT | LEFT]`) or clipped**: [DX12 Offscreen-Eye + Coherent UI Alpha Compositing](dx12-offscreen-eye-ui-compositing.md)
- **Nearby buildings/characters dedrawing out to skybox at select camera angles**: [DX12 Offscreen-Eye + Coherent UI Alpha Compositing](dx12-offscreen-eye-ui-compositing.md#related-pitfalls--guardrails)
- **Flat-vs-SBS frame flickering under `vkd3d-proton`**: [DX12 Offscreen-Eye + Coherent UI Alpha Compositing](dx12-offscreen-eye-ui-compositing.md#related-pitfalls--guardrails)

## Quick Lookup by Engine / API

- **Insomniac Engine / DirectX 12 / `vkd3d-proton` / Coherent Gameface**: [DX12 Offscreen-Eye + Coherent UI Alpha Compositing](dx12-offscreen-eye-ui-compositing.md)

## Quick Lookup by Fix Pattern

- **`resource-barrier-ui-probe` + `premultiplied-alpha-sbs-blend` + `fullscreen-triangle-pso`**: [DX12 Offscreen-Eye + Coherent UI Alpha Compositing](dx12-offscreen-eye-ui-compositing.md)
