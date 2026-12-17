# Decima Dual-View SBS: Screen-Depth UI Overlay & Fixed DRS Render Scale

Verified in Death Stranding 2 (`steam:3280350`, Decima Engine, D3D12 under Proton) and reusable for future Decima or combined-composite DX12 dual-view SBS ports.

## 1. Isolating a Combined Scene+UI Composite (`UiComposite`)

In Decima, the final `UiComposite` pass (`RenderSystem::CompositeAndPresent` / `AAResolver::Resolve` -> fullscreen composite draw) samples **both** the already-split side-by-side scene and the 2D UI overlay texture in a single fullscreen draw. Naively replaying that draw twice into `[0..W/2)` and `[W/2..W)` double-squishes the entire SBS scene into each eye.

**Clean two-step split:**
1. Hook `UiComposite` (`SiteKind::Hook`), extract the active `ID3D12Resource*` UI overlay texture (`ui_res`), and publish it to the `IDXGISwapChain::Present` hook (`SetUiOverlayResource(ui_res)`).
2. Swap the `ui` argument passed into the original `UiComposite` to Decima's empty/transparent dummy UI resource (`rs + 0xb0 -> +0x338 -> +0x20`). Decima then resolves and writes only the SBS scene to the swapchain backbuffer cleanly.
3. Inside `IDXGISwapChain::Present` (before calling the real `Present`), a ring-buffered D3D12 graphics pass (`Ds2UiOverlayPass`, using the captured `ID3D12CommandQueue` and per-backbuffer command allocators/descriptors) draws `ui_res` with standard alpha blending (`SRC_ALPHA` / `INV_SRC_ALPHA`) into two half-width viewports: `[0..W/2)` and `[W/2..W)`.

### Handling 32:9 UI Centered in a 1920x1080 Texture
When the swapchain is `3840x1080` (`32:9`), Decima's UI module lays out `16:9` HUD/menus inside the center half (`u in [0.25, 0.75]`) of the `1920x1080` UI texture. Sampling full `[0, 1]` horizontally squashes the UI to 50% width in each eye. Sampling `float2(0.25 + uv.x * 0.5, uv.y)` restores full `16:9` aspect in both `[0..1920)` and `[1920..3840)` at `0 px` disparity.

## 2. Fixed Internal Render Scale (`render_scale`) Without Temporal History Bleed

When temporal AA / PICO / FSR / DLSS is disabled (`aa_mode = 0`, `drs_on = 0`) to avoid cross-eye history contamination in dual-view SBS, Decima's DRS updater (`0x25d5640`) sets the active scale (`RS + 0xa14`) to `min(RS + 0x5d4, 1.0f)`, and `AAResolver` mode `0` upscales from the scaled internal rect to the full backbuffer.

Writing a configurable `render_scale` (clamped to `[0.50, 1.00]`, default `0.75`) to `RS + 0x5d4` while `drs_on = 0` (`RS + 0x9c8`) scales the internal scene render rect cleanly (`1920x1080` -> `1440x816` at `0.75`, i.e. `720x816` per eye) without temporal ghosting or seam bleeding, lifting dual-view gameplay from `27.6–27.9 fps` (`1.00`) to `30.0–30.1 real fps` (`0.75`).
