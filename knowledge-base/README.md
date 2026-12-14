# Flat-to-3D Knowledge Base

Reusable engineering patterns, root-cause diagnoses, and rendering-pipeline playbooks discovered while building and verifying stereoscopic 3D mods on Linux / Proton / SteamOS for `3840x1080` Full-SBS displays (such as Xreal One Pro).

- **Wiki entries:** [`wiki/`](wiki/README.md)
- **How to search by tag:**

```bash
rg -n "coherent-gameface|invisible-boot-menu|resource-barrier-ui-probe" knowledge-base/wiki/
```

## Tag Taxonomy

Every wiki entry includes YAML frontmatter and a visible tag table using these dimensions:

| Dimension | Purpose | Examples |
|---|---|---|
| `engine` | Game engine & rendering architecture | `insomniac-engine`, `unreal-engine`, `glacier`, `decima`, `northlight` |
| `api` | Graphics / presentation / translation layer | `directx-12`, `directx-11`, `dxgi`, `vkd3d-proton`, `dxvk` |
| `ui-middleware` | UI / HUD rendering system | `coherent-gameface`, `scaleform`, `imgui`, `html5-offscreen-ui` |
| `game-types` | Genre & stereo injection approach | `third-person-action`, `open-world`, `native-dual-eye-hook`, `offscreen-view-stereo` |
| `display` | Target display & host environment | `xreal-one-pro`, `full-sbs-3840x1080`, `steamos-desktop`, `proton` |
| `symptoms` | Observable failure modes | `invisible-boot-menu`, `black-opening-videos`, `2d-3d-montage-flicker`, `frustum-dedraw-culling` |
| `fix-pattern` | Reusable solution pattern | `resource-barrier-ui-probe`, `premultiplied-alpha-sbs-blend`, `fullscreen-triangle-pso` |

## Entry Template

```markdown
---
title: Short Descriptive Title
date: YYYY-MM-DD
engine: [...]
api: [...]
ui-middleware: [...]
game-types: [...]
display: [...]
symptoms: [...]
fix-pattern: [...]
---

# Title

## Tags
...

## Symptoms
...

## Root Cause
...

## Discovery Playbook
...

## Production Fix
...

## Related Pitfalls & Guardrails
...
```
