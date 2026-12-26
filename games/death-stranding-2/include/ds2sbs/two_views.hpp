// SPDX-License-Identifier: GPL-3.0-only
// Flat to 3D — Death Stranding 2 (`steam:3280350`) two real views in one frame (#446, ruling 78).
//
// The game's RenderSystem takes a set of view records each frame. With one record (flat play) the
// DLL passes a set of two: the game's record, and a copy marked as view 1. Each record gets half of
// the screen rect and its own eye camera, so the game draws both eyes side by side in one frame.
//
// Every code site below is found by a masked byte pattern that must match exactly once in `.text`
// (ruling 52). If one does not, the DLL changes nothing and the game runs flat. All sites are
// written at process start (static load, before any game thread exists). The 61 patches are
// neutral with one view: each either changes what happens when a view's index differs from the
// main view index, fixes a swapped x0/y0 clip add where x0 == y0 == 0, or removes a `sub reg, x0`
// where `x0 == 0` for the single view. The table and the
// math here are plain C++ so the host tests can read and run them (`tools/re/test_ds2_decima.py`).

#pragma once

#include <cstddef>
#include <cstdint>

#include "ds2sbs/decima_types.hpp"

namespace ds2sbs::two_views {

/// What the DLL does at a site.
enum class SiteKind : std::uint8_t {
    Hook,      // prologue trampoline; `old_bytes` is the copied prologue
    Function,  // a game function the DLL calls; `old_bytes` is its first bytes
    RipRead,   // a `mov reg, [rip+disp32]` whose target is a global the DLL reads
    Patch,     // `old_bytes` are replaced by `new_bytes`
};

struct Site {
    const char* name;
    SiteKind kind;
    const char* pattern;    // IDA style, `??` = any byte
    std::size_t offset;     // from the pattern match to the site
    const char* old_bytes;  // checked at the site before anything is changed
    const char* new_bytes;  // `Patch` only; same length as `old_bytes`
};

// Patterns derived with `tools/xmatch/probe.py` on DS2.exe 1.10.89.0; each matches once in `.text`.
// The hook map `docs/hooks/3280350-death-stranding-2.md` ("Two real views") lists the RVAs.
// clang-format off
inline constexpr Site kSites[] = {
    // Two views: RenderSystem source-set consumer (rs, set, ...).
    {"SourceSetConsumer", SiteKind::Hook,
     "48 8B C4 56 41 56 48 81 EC 48 01 00 00 48 83 B9 A8 00 00 00 00", 0,
     "48 8B C4 56 41 56 48 81 EC 48 01 00 00 48 83 B9 A8 00 00 00 00", ""},
    // #548: RenderSystem target-pool allocator/resizer (rs, cfg); applies AA-off before and after
    // pool creation while stereo is active so startup FSR/upscaler settings do not allocate the
    // internal post-processor target pool at reduced upscaler dimensions (1-view neutral).
    {"CreateOrResizeTargets", SiteKind::Hook,
     "48 89 4C 24 08 55 53 56 57 41 54 41 55 41 56 41 57 48 8D 6C 24 E1 48 81 EC B8 00 00 00 65 48 8B 04 25 58 00 00 00", 0,
     "48 89 4C 24 08 55 53 56 57 41 54 41 55 41 56 41 57", ""},
    // UI per eye: RenderSystem UI composite pass (rs, ctx, scene, ui, mode, scaled, aa, flag).
    {"UiComposite", SiteKind::Hook,
     "4C 89 44 24 18 55 56 57 41 54 41 56 41 57 48 81 EC 88 00 00 00", 0,
     "4C 89 44 24 18 55 56 57 41 54 41 56 41 57 48 81 EC 88 00 00 00", ""},
    // #530: PostProcessor final tonemap (this, size_opt, view_rec, unused, cb_1a0).
    {"FinalTonemap", SiteKind::Hook,
     "48 8B C4 53 48 81 EC 70 02 00 00 C5 7A 2C 91 D4 09 00 00", 0,
     "48 8B C4 53 48 81 EC 70 02 00 00 C5 7A 2C 91 D4 09 00 00", ""},
    // #530: PostProcessor shared auto-exposure update; skipped for View 1 (u0 > 0) so both eyes
    // tonemap with View 0's exposure instead of double-stepping adaptation on View 1.
    {"AutoExposure", SiteKind::Hook,
     "48 8B C4 4C 89 40 18 55 56 57 41 55 48 8D 68 D9 48 81 EC B8 00 00 00", 0,
     "48 8B C4 4C 89 40 18 55 56 57 41 55 48 8D 68 D9", ""},
    // #530: Per-view volumetric fog screen-space resolve wrapper and inner command-list recorder;
    // records both eyes into the single async fog-resolve command list before its fence submit.
    {"VolumetricFogResolve", SiteKind::Hook,
     "48 89 5C 24 10 48 89 6C 24 18 57 48 83 EC 40 48 63 3D ?? ?? ?? ?? 48 8B 6C F9 08 83 E7 03", 0,
     "48 89 5C 24 10 48 89 6C 24 18 57 48 83 EC 40", ""},
    {"VolFogRecordView", SiteKind::Hook,
     "40 53 56 57 41 54 41 55 41 56 41 57 B8 70 13 00 00", 0,
     "40 53 56 57 41 54 41 55 41 56 41 57 B8 70 13 00 00", ""},
    // #530: Per-view volumetric clouds/sky pass wrapper; invoked for each view in stereo so View 1
    // renders its [cloudW/2..cloudW) viewport/scissor half of the shared cloud/sky target.
    {"VolumetricClouds", SiteKind::Hook,
     "48 89 5C 24 10 48 89 6C 24 18 56 48 81 EC 00 01 00 00 48 8B 05 ?? ?? ?? ?? 48 8B EA", 0,
     "48 89 5C 24 10 48 89 6C 24 18 56 48 81 EC 00 01 00 00", ""},
    // #530: Render-graph job wrapper for compute volumetric clouds & atmospheric sky scattering;
    // invokes VolumetricCloudsCompute per eye in stereo so View 1 populates its half of sky/clouds.
    {"VolumetricCloudsJob", SiteKind::Hook,
     "48 83 EC 28 48 8B CA E8 ?? ?? ?? ?? B0 01 48 83 C4 28 C3 CC CC CC CC CC CC CC CC CC CC CC CC CC 48 83 EC 28 48 8B CA E8", 0,
     "48 83 EC 28 48 8B CA E8 34 FD 00 00 B0 01", ""},
    // #530: Per-view cloud raymarch + temporal resolve recorder inside VolumetricCloudsCompute;
    // records both eyes into the single async compute command list before its 0->1 fence submit,
    // swapping each eye's temporal cloud reprojection state in VolCloudsMgr.
    {"VolCloudsRecordView", SiteKind::Hook,
     "48 89 5C 24 08 48 89 6C 24 10 48 89 74 24 18 48 89 7C 24 20 41 56 48 81 EC 20 01 00 00", 0,
     "48 89 5C 24 08 48 89 6C 24 10 48 89 74 24 18 48 89 7C 24 20", ""},
    // #530: Per-view scene refraction / SSR mip-pyramid job wrapper and inner command-list
    // recorder; dispatches full two-eye atlas width so SSSR ClassifyTiles/Intersect/Denoiser
    // populate ReflectionTexture across both eyes [0..right.x1).
    {"SceneRefractionMip", SiteKind::Hook,
     "48 89 5C 24 10 48 89 6C 24 18 56 48 83 EC 40 48 63 35 ?? ?? ?? ?? 48 8B 6C F2 08 83 E6 03 80 3D", 0,
     "48 89 5C 24 10 48 89 6C 24 18 56 48 83 EC 40", ""},
    {"RefractionRecordView", SiteKind::Hook,
     "48 89 4C 24 08 53 56 57 41 54 41 56 48 81 EC 90 06 00 00", 0,
     "48 89 4C 24 08 53 56 57 41 54 41 56 48 81 EC 90 06 00 00", ""},
    // #530: 13-mip DepthDownSamples AmdSpd pyramid builder ([[rs+0xd0]+0x8a8], bound at
    // [view+0x1230] for refractive draws and SSR). Dispatches from (0,0) using only
    // desc[+0x240] = (x1 - x0) / nviews; doubled on single-eye calls so all 13 mips cover [0..x1).
    {"AmdSpdSceneColor", SiteKind::Hook,
     "48 89 5C 24 08 55 56 57 41 54 41 55 41 56 41 57 48 8D AC 24 B0 FE FF FF", 0,
     "48 89 5C 24 08 55 56 57 41 54 41 55 41 56 41 57", ""},
    // #548: ScreenSpaceShadows producer; stashes full-view rect origin (ox, oy) in TLS so
    // ScreenSpaceShadowPartition and ScreenSpaceShadowCamMatrix translate L.xy and c4 into View 1's
    // atlas sub-rect [ox..x1) (1-view neutral when ox == oy == 0).
    {"ScreenSpaceShadows", SiteKind::Hook,
     "40 57 41 55 41 56 41 57 48 81 EC 28 05 00 00 48 8B 05 ?? ?? ?? ?? 48 33 C4 48 89 84 24 70 04 00 00", 0,
     "40 57 41 55 41 56 41 57 48 81 EC 28 05 00 00", ""},
    // #530 / #539 / #548: Screen-space far-sun-shadow 64x64 4-quadrant tile partitioner. Subtracts
    // full-view (ox, oy) from the clipped rect for local wavefront partitioning, then adds (ox, oy)
    // only to L.xy (out_srt[0..1]) while keeping WaveOffset relative (1-view neutral).
    {"ScreenSpaceShadowPartition", SiteKind::Hook,
     "48 89 5C 24 18 55 56 57 41 54 41 55 41 56 41 57 48 83 EC 50 49 8B D8", 0,
     "48 89 5C 24 18 55 56 57 41 54 41 55 41 56 41 57", ""},
    // #548: Camera-matrix helper called right after ScreenSpaceShadows stores local SamplingBounds
    // c4 = {0.5, 0.5, W-0.5, H-0.5} at out_mat + 0xC0; translates c4 by (ox, oy, ox, oy) on View 1.
    {"ScreenSpaceShadowCamMatrix", SiteKind::Hook,
     "40 53 48 81 EC 70 01 00 00 48 8B C2 48 8B D9 48 8B C8 48 8D 94 24 A0 00 00 00", 0,
     "40 53 48 81 EC 70 01 00 00 48 8B C2 48 8B D9", ""},
    // #540: Per-view CB builder. Refractive materials (camera-lens water droplets) read C3[51].z
    // (CB+0x338) as the mirror-fold bound D.x = C3[50].x * texSize.x * C3[51].z while sky/cloud
    // shaders require C3[51].x (CB+0x330) = 1/view_w. Overwriting only CB+0x338 = float(rect.x1)
    // when rect.x0 != 0 fixes View-1 droplet refraction without perturbing CB+0x330 (1-view neutral).
    {"BuildPerViewCb", SiteKind::Hook,
     "48 8B C4 53 56 57 41 56 41 57 48 81 EC 40 05 00 00 C5 FC 10 82 30 04 00 00", 0,
     "48 8B C4 53 56 57 41 56 41 57 48 81 EC 40 05 00 00", ""},
    // #548: StencilHighlight::Render (self, ctx, view_rec) copies the highlighted scene sub-rect
    // into an origin-zero scratch target using {0, 0, w/Wa, h/Ha} instead of
    // {x0/Wa, y0/Ha, x1/Wa, y1/Ha}, causing View-1 cargo/enemy stencil highlights to sample View 0.
    // Stash View 1's normalized atlas UV endpoints in TLS and apply them in StencilHighlightBlit
    // on Draw 1 (1-view neutral when x0 == y0 == 0).
    {"StencilHighlightRender", SiteKind::Hook,
     "48 8B C4 48 89 58 08 48 89 70 10 48 89 78 18 4C 89 60 20 41 55 41 56 41 57 48 81 EC 40 01 00 00 4D 8B A0 08 02 00 00", 0,
     "48 8B C4 48 89 58 08 48 89 70 10 48 89 78 18", ""},
    {"StencilHighlightBlit", SiteKind::Hook,
     "48 89 5C 24 18 55 56 57 41 54 41 55 41 56 41 57 48 8D AC 24 60 FE FF FF 48 81 EC A0 02 00 00", 0,
     "48 89 5C 24 18 55 56 57 41 54 41 55 41 56 41 57", ""},
    // #530: Compute volumetric clouds & sky pass called by VolumetricCloudsJob(view_list).
    {"VolumetricCloudsCompute", SiteKind::Function,
     "40 53 55 41 57 48 83 EC 70 48 8B 05 ?? ?? ?? ?? 4C 8B F9 48 8B 98 20 09 00 00", 0,
     "40 53 55 41 57 48 83 EC 70", ""},
    // Per-eye camera: CameraState::SetFromViewFrustumInfo(camera, frustum).
    {"CameraStateSetFromFrustum", SiteKind::Function,
     "48 89 5C 24 18 56 57 41 56 48 81 EC F0 00 00 00 48 8B 05 ?? ?? ?? ?? 48 33 C4 48 89 84 24 E0 00 00 00 C5 FC 10 02", 0,
     "48 89 5C 24 18 56 57 41 56 48 81 EC F0 00 00 00", ""},
    // Per-eye camera: fills a view record from a camera (record, camera, record + 0x200).
    {"RecordFromCamera", SiteKind::Function,
     "48 8B C4 48 89 58 10 48 89 70 18 57 41 56 41 57 48 81 EC A0 00 00 00", 0,
     "48 8B C4 48 89 58 10 48 89 70 18", ""},
    // Post-processing for view 1: PostProcessingJobID reads the view-mode array pointer.
    {"ViewModeArrayRead", SiteKind::RipRead,
     "48 8B 05 ?? ?? ?? ?? 41 80 3C 06 01 0F 87 ?? ?? ?? ?? C5 FC 10 85 B0 00 00 00", 0,
     "48 8B 05", ""},
    // #511: PostProcessor::RenderView feature bitmask global pointer.
    {"PostProcMaskRead", SiteKind::RipRead,
     "8B 35 ?? ?? ?? ?? 85 F6 74 1A F7 C6 FF DF FF FF 75 08", 0,
     "8B 35", ""},
    // #530: Main-view index global read in VolumetricFogResolve (`movsxd rdi, [rip+disp32]`).
    {"MainViewIndexRead", SiteKind::RipRead,
     "48 63 3D ?? ?? ?? ?? 48 8B 6C F9 08 83 E7 03 80 3D ?? ?? ?? ?? 00", 0,
     "48 63 3D", ""},
    // #530: VolumetricClouds takes its view index from `[rbp+0x04]` (set by HookVolumetricClouds).
    {"VolumetricCloudsViewArg", SiteKind::Patch,
     "48 63 05 ?? ?? ?? ?? B9 20 00 08 00 48 89 BC 24 10 01 00 00 48 8B 6C C5 08", 0,
     "48 63 05 21 27 CB 03", "48 63 45 04 90 90 90"},
    // #530: LookupViewSunLight tests bit 0 instead of `1 << view_index` (1-view neutral: r14d == 0)
    // so View 1 finds the active directional sun in VolClouds, VolFogResolve, and RenderLightsJob.
    {"LookupSunViewZero", SiteKind::Patch,
     "4C 63 4F 10 41 8B CE C5 FA 10 25 ?? ?? ?? ?? 41 B8 01 00 00 00", 4,
     "41 8B CE", "31 C9 90"},
    // #530: Per-view visibility culling mask & main-view context bit give View 1 full atmosphere/fog.
    {"ViewCullMainMask", SiteKind::Patch,
     "45 3B D7 75 1D 8B 8B 94 06 00 00 85 C9 74 0C 83 E9 01", 3, "75 1D", "90 90"},
    {"ViewContextMainBit", SiteKind::Patch,
     "41 3B D7 8B C7 0F 94 C0 FF C2 09 81 A0 9B FF FF", 5, "0F 94 C0", "B0 01 90"},
    // Lighting: PrioritizeLights loops over the job's view count, not the main-view index.
    {"PrioritizeLightsViewLoop", SiteKind::Patch,
     "48 63 35 ?? ?? ?? ?? 4C 8D 3D ?? ?? ?? ?? 33 DB 89 75 9F", 0,
     "48 63 35 5C 5D C6 03", "48 63 32 48 FF CE 90"},
    // Full grading for view 1: ApplyColorize takes the main-view branch and skips the non-main
    // target zero-clear right before ApplyColorize runs.
    {"ApplyColorizeMainView", SiteKind::Patch,
     "3B F2 75 04 33 C9 EB 05 B9 01 00 00 00", 2, "75 04", "90 90"},
    {"ApplyColorizeSkipClear", SiteKind::Patch,
     "0F 85 ?? ?? ?? ?? 3B F2 0F 84 90 00 00 00 4C 8B B7 B0 00 00 00", 8,
     "0F 84 90 00 00 00", "E9 91 00 00 00 90"},
    // Full quality for view 1: gates that give non-main views the mirror-view path.
    {"WaterSurfaceDepth", SiteKind::Patch,
     "0F 85 ?? ?? ?? ?? 48 8B 3D ?? ?? ?? ?? 8B DE 83 E3 03", 0, "0F 85 ED 00 00 00", "90 90 90 90 90 90"},
    {"LightComposeMirrorSkip", SiteKind::Patch,
     "74 19 E8 ?? ?? ?? ?? 48 85 C0 74 0F E8 ?? ?? ?? ?? 80 78 63 00 0F 85 ?? ?? ?? ?? 48 8B 8F 80 00 00 00", 0, "74 19", "EB 19"},
    {"LightComposeDdgiPass0", SiteKind::Patch,
     "0F 85 ?? ?? ?? ?? 4C 8B 35 ?? ?? ?? ?? 8B DE B9 10 12 00 00", 0, "0F 85 B8 00 00 00", "90 90 90 90 90 90"},
    {"FullResCustomForward", SiteKind::Patch,
     "0F 85 ?? ?? ?? ?? 48 8B 35 ?? ?? ?? ?? 8B DF 83 E3 03", 0, "0F 85 C3 01 00 00", "90 90 90 90 90 90"},
    {"ForwardBgFgOutlineBg", SiteKind::Patch,
     "75 76 48 8B 0D ?? ?? ?? ?? E8 ?? ?? ?? ?? 4C 8B 85 80 00 00 00", 0, "75 76", "90 90"},
    {"ForwardBgFgOutlineFg", SiteKind::Patch,
     "75 37 48 8B 0D ?? ?? ?? ?? E8 ?? ?? ?? ?? 4C 8B 85 80 00 00 00", 0, "75 37", "90 90"},
    {"GBufferFinalizeMirrorFlag", SiteKind::Patch,
     "74 1A E8 ?? ?? ?? ?? 48 85 C0 74 10 E8 ?? ?? ?? ?? 80 78 63 00", 0, "74 1A", "EB 1A"},
    {"GBufferFinalizeFull", SiteKind::Patch,
     "0F 85 ?? ?? ?? ?? 4C 8B C6 48 8B D3 49 8B CE", 0, "0F 85 F9 01 00 00", "90 90 90 90 90 90"},
    // #530: GBufferFinalize auxiliary pass dispatches from (0,0) with w = x1 - x0; NOP
    // `sub edx, [r8+0x200]` so View 1 covers [0..x1) (neutral for one view where x0 == 0).
    {"GBufferFinalizeFullWidth", SiteKind::Patch,
     "67 41 8B 90 08 02 00 00 45 8B 88 0C 02 00 00 41 2B 90 00 02 00 00 45 2B 88 04 02 00 00", 15,
     "41 2B 90 00 02 00 00", "90 90 90 90 90 90 90"},
    // #530: Half-res GBuffer downscale dispatches from (0,0) with w = x1 - x0,
    // leaving View 1's [x0/2..x1/2) unwritten; NOP `sub eax, [r9+0x200]` so it covers [0..x1/2).
    {"GBufferDownscaleFullWidth", SiteKind::Patch,
     "41 8B 81 08 02 00 00 48 8B FA 41 2B 81 00 02 00 00 48 8B D9", 10,
     "41 2B 81 00 02 00 00", "90 90 90 90 90 90 90"},
    // #530: PostProcessor refraction scene-color copy blits from (0,0) with w = x1 - x0, leaving
    // View 1's [x0..x1) unwritten for camera-lens raindrops; NOP `sub edx, r8d` (1-view x0 == 0).
    {"RefractionCopyFullWidth", SiteKind::Patch,
     "C4 C1 F9 7E C0 C4 E3 F9 16 C2 01 C5 E8 57 D2 48 8B C2 4C 8D 4C 24 40 48 C1 E8 20 41 2B D0", 27,
     "41 2B D0", "90 90 90"},
    // #530: SSRWaterDome raymarch writes ReflectionTexture ([view+0x12b0], sampled by camera-lens
    // raindrops & SSRComposite) using PixelToWorldUnproject(&view->rect) for threads [x0..x1) with
    // zero viewport offset in SSRWaterDomeSRT, yet `sub edi, [rsp+0x40]` truncated Dispatch to
    // [0..x1-x0), leaving View 1's [x0..x1) (u >= 0.30) unwritten; NOP so Dispatch covers [0..x1).
    {"SSRWaterDomeFullWidth", SiteKind::Patch,
     "2B 74 24 44 41 B9 01 00 00 00 2B 7C 24 40 48 8B CB C6 44 24 20 00", 10,
     "2B 7C 24 40", "90 90 90 90"},
    // #530: ForwardRefractionMip post-forward (0,0)-origin compute pass on SceneColor has no CB
    // viewport offset; NOP `sub ecx, eax` (x1 - x0) so View 1 covers [0..x1) (1-view eax == 0).
    {"ForwardPostComputeFullWidth", SiteKind::Patch,
     "48 8B 9C 24 40 0B 00 00 8B 97 60 11 00 00 44 8B 87 68 11 00 00 41 3B D0 74 24 8B 87 6C 11 00 00 39 87 64 11 00 00 74 16 C5 F8 10 87 60 11 00 00 C5 F9 7E C0 C4 E3 79 16 C1 02 2B C8 EB 30", 58,
     "2B C8", "90 90"},
    // #530: ORDER_FWDBG pass 0x5e runs right after both eyes' Sky/Atmosphere composite into
    // SceneColor and right before ORDER_FWDBG / FullResCustomForward refractive draws (camera-lens
    // water droplets) sample PreForwardSceneColor. In non-override gameplay the full-atlas
    // SceneColor -> PreForwardSceneColor copy is skipped, leaving View 1 [x0..x1) at (0,0,0);
    // run that copy on View 1 (`[rsp+0x70] != 0`, 1-view neutral where `[rsp+0x70]` is always 0).
    {"OrderFwdbgPreForwardCopy", SiteKind::Patch,
     "83 7C 24 74 5E 75 62 80 3D ?? ?? ?? ?? 00 74 59 48 8B 05 ?? ?? ?? ?? 48 8B D3 48 8B 88 D0 00 00 00", 7,
     "80 3D 12 D3 B9 07 00 74 59", "83 7C 24 70 00 74 5B 90 90"},
    {"SsaoJob", SiteKind::Patch,
     "0F 84 ?? ?? ?? ?? E8 ?? ?? ?? ?? 48 85 C0 0F 84 ?? ?? ?? ?? E8 ?? ?? ?? ?? 80 78 62 00", 0, "0F 84 88 00 00 00", "E9 89 00 00 00 90"},
    {"SsaoMainPath", SiteKind::Patch,
     "0F 95 C3 88 5C 24 68 E8 ?? ?? ?? ?? 48 85 C0", 0, "0F 95 C3", "30 DB 90"},
    // #539: ScreenSpaceShadows clip-rect builder adds r8 (rect.y0) to x_max and rdx (rect.x0) to
    // y_min, causing View 1 (x0 > 0, y0 == 0) to early-exit when x0 + x_min >= y0 + x_max; swap
    // back to rdx + x_max and r8 + y_min (1-view neutral where x0 == y0 == 0).
    {"ScreenSpaceShadowClipX1", SiteKind::Patch,
     "EB 05 3B C3 0F 4F C3 C5 A2 59 49 0C C5 A2 5C D1 45 8D 1C 00 C5 F8 57 C0 C5 FA 2A C6", 16,
     "45 8D 1C 00", "44 8D 1C 02"},
    {"ScreenSpaceShadowClipY0", SiteKind::Patch,
     "41 8B C1 EB 05 3B C6 0F 4F C6 C5 A2 59 49 04 44 8D 0C 10 C5 A2 5C C9 C5 F2 59 C4", 15,
     "44 8D 0C 10", "45 8D 0C 00"},
    // #539: ScreenSpaceShadows writes `(view_index != 1) ? 1.0f : 0.0f` into CB+0xB0, forcing
    // View 1 onto the non-primary branch; force `al = 1` (1-view neutral where r8d == 0 != 1).
    {"ScreenSpaceShadowMainFlag", SiteKind::Patch,
     "41 83 F8 01 C5 F8 11 94 24 20 02 00 00 0F 95 C0 C5 FA 2A C0 48 8B 84 24 88 05 00 00", 13,
     "0F 95 C0", "B0 01 90"},
    // #539: SSAO / XeGTAO dispatches from (0,0) with w = x1 - x0 and zero ViewportOrigin offset,
    // leaving View 1's [x0..x1) of TI_SSAO_OUTPUT unwritten (0.0 = full occlusion, ~2x darker
    // cast shadows); NOP the 4 `sub reg, [view+0x200]` width subtractions (1-view neutral x0 == 0).
    {"SsaoDispatchFullWidth", SiteKind::Patch,
     "41 8B 90 08 02 00 00 4D 8B F0 41 2B 90 00 02 00 00 41 8B 88 0C 02 00 00 41 2B 88 04 02 00 00", 10,
     "41 2B 90 00 02 00 00", "90 90 90 90 90 90 90"},
    {"SsaoCbFullWidth", SiteKind::Patch,
     "C5 F0 57 C9 C5 F2 2A C8 41 8B 86 08 02 00 00 41 2B 86 00 02 00 00 80 3D ?? ?? ?? ?? 00 C5 F8 57 C0", 15,
     "41 2B 86 00 02 00 00", "90 90 90 90 90 90 90"},
    {"SsaoTemporalFullWidth", SiteKind::Patch,
     "C5 E8 57 D2 C5 EA 2A D0 41 8B 86 08 02 00 00 41 2B 86 00 02 00 00 C5 FA 2A C8 41 8B 86 1C 02 00 00", 15,
     "41 2B 86 00 02 00 00", "90 90 90 90 90 90 90"},
    {"SsaoTemporalPrevFullWidth", SiteKind::Patch,
     "C5 D8 57 E4 C5 DA 2A E0 41 8B 86 18 02 00 00 41 2B 86 10 02 00 00 C5 F2 2A C8", 15,
     "41 2B 86 10 02 00 00", "90 90 90 90 90 90 90"},
    {"SsaoUpsampleFullWidth", SiteKind::Patch,
     "0F 95 C1 66 89 84 24 98 0B 00 00 41 2B 9E 00 02 00 00 41 2B BE 04 02 00 00 D3 EB D3 EF", 11,
     "41 2B 9E 00 02 00 00", "90 90 90 90 90 90 90"},
    {"ColorizeVolumetricFog", SiteKind::Patch,
     "74 03 44 8B F9 4C 8B AA 38 01 00 00 C4 41 78 10 B6 00 02 00 00", 0, "74 03", "EB 03"},
    {"ColorizeRealSrv", SiteKind::Patch,
     "74 32 48 8D 0D ?? ?? ?? ?? E8 ?? ?? ?? ?? 4C 8B 15 ?? ?? ?? ??", 0, "74 32", "EB 32"},
    {"ComposeMainFlag", SiteKind::Patch,
     "0F 94 C3 88 5C 24 40 E8 ?? ?? ?? ?? 48 85 C0", 0, "0F 94 C3", "B3 01 90"},
    {"ComposePipeline", SiteKind::Patch,
     "8B 05 ?? ?? ?? ?? C5 78 28 8C 24 50 4E 00 00 41 39 85 9C 08 00 00 75 1B", 22, "75 1B", "90 90"},
    {"ComposeSubPass", SiteKind::Patch,
     "75 0B 48 8B D6 49 8B CE E8 ?? ?? ?? ?? 41 B9 C6 D3 D7 59", 0, "75 0B", "90 90"},
    {"ComposeRealTexture", SiteKind::Patch,
     "75 14 48 8B 0D ?? ?? ?? ?? 4C 8D 84 24 E0 06 00 00 E8 ?? ?? ?? ??", 0, "75 14", "90 90"},
    {"DdgiSampling", SiteKind::Patch,
     "75 25 41 0F B7 50 04 BE 01 00 00 00 0F B6 C2", 0, "75 25", "90 90"},
    {"ForwardRealSrv", SiteKind::Patch,
     "74 36 48 8D 0D ?? ?? ?? ?? E8 ?? ?? ?? ?? C6 84 24 9C 00 00 00 00", 0, "74 36", "EB 36"},
    {"ForwardMode", SiteKind::Patch,
     "41 0F 44 C7 89 44 24 28 48 89 7C 24 20 E8 ?? ?? ?? ??", 0, "41 0F 44 C7", "44 89 F8 90"},
    {"ForwardSubMode", SiteKind::Patch,
     "41 0F 44 C4 89 44 24 28 48 89 7C 24 20 E8 ?? ?? ?? ?? 4D 8B CF", 0, "41 0F 44 C4", "44 89 E0 90"},
    {"ForwardCollectMainFlag", SiteKind::Patch,
     "75 03 83 C8 08 44 8B 65 7F 48 8D 4E 28 8B 55 DF", 0, "75 03", "90 90"},
    {"ForwardCollectMirrorSkipA", SiteKind::Patch,
     "74 23 E8 ?? ?? ?? ?? 48 85 C0 74 16 E8 ?? ?? ?? ?? 45 0F B6 E4 80 78 63 00", 0,
     "74 23", "EB 23"},
    {"ForwardCollectMirrorSkipB", SiteKind::Patch,
     "0F 84 91 00 00 00 E8 ?? ?? ?? ?? 48 85 C0 0F 84 83 00 00 00 E8 ?? ?? ?? ?? 80 78 63 00", 0,
     "0F 84 91 00 00 00", "E9 92 00 00 00 90"},
    {"ForwardRefractionMipMirrorSkip", SiteKind::Patch,
     "74 27 E8 ?? ?? ?? ?? 48 85 C0 74 1D E8 ?? ?? ?? ?? 80 78 63 00", 0,
     "74 27", "EB 27"},
    {"OutlineDrawMode", SiteKind::Patch,
     "0F 44 C1 48 8D 8C 24 C0 00 00 00 89 44 24 28 48 8D 44 24 50", 0, "0F 44 C1", "31 C0 90"},
    {"OutlinePrepare", SiteKind::Patch,
     "0F 85 ?? ?? ?? ?? 49 8B 06 49 8D 7F 50 48 89 84 24 A0 01 00 00", 0, "0F 85 B9 02 00 00", "90 90 90 90 90 90"},
    {"LightPreparePingpong", SiteKind::Patch,
     "75 2A 48 8B 84 31 70 DA FF FF 0F B7 40 04 C0 E8 04", 0, "75 2A", "90 90"},
    {"LightWorkerMirrorSkip", SiteKind::Patch,
     "74 19 E8 ?? ?? ?? ?? 48 85 C0 74 0F E8 ?? ?? ?? ?? 80 78 63 00 0F 85 ?? ?? ?? ?? 41 83 7E 20 00", 0, "74 19", "EB 19"},
    {"LightHelperMirrorSkip", SiteKind::Patch,
     "74 19 E8 ?? ?? ?? ?? 48 85 C0 74 0F E8 ?? ?? ?? ?? 80 78 63 00 0F 85 ?? ?? ?? ?? 48 8B 84 24 F0 10 00 00", 0, "74 19", "EB 19"},
    {"LightParamMain", SiteKind::Patch,
     "0F 94 C0 88 44 24 28 49 8B D7 48 89 4C 24 20", 0, "0F 94 C0", "B0 01 90"},
    {"VolumetricA", SiteKind::Patch,
     "0F 85 ?? ?? ?? ?? 48 8B 06 48 8D 55 30 48 8B CE", 0, "0F 85 BD 03 00 00", "90 90 90 90 90 90"},
    {"VolumetricB", SiteKind::Patch,
     "0F 85 ?? ?? ?? ?? 49 8B 45 00 48 8D 55 70 49 8B CD", 0, "0F 85 03 05 00 00", "90 90 90 90 90 90"},
    {"MainViewEarlyReturn", SiteKind::Patch,
     "4D 63 F1 33 FF 44 3B 35 ?? ?? ?? ?? 49 8B F0 4C 8B FA 4C 8B E9 74 07", 21, "74 07", "EB 07"},
    {"SecondaryLight", SiteKind::Patch,
     "0F 85 ?? ?? ?? ?? C4 C1 7A 10 86 10 08 00 00 C5 FA 6F 2D ?? ?? ?? ?? C4 C1 7B 10 A6 08 08 00 00", 0, "0F 85 3D 03 00 00", "90 90 90 90 90 90"},
    {"LightSubPass", SiteKind::Patch,
     "75 69 48 8D 84 24 A0 01 00 00 45 8B C8 4C 8B 84 24 C0 00 00 00", 0, "75 69", "90 90"},
    {"LightSubCall", SiteKind::Patch,
     "75 15 48 89 44 24 28 45 8B C7 48 8B CF", 0, "75 15", "90 90"},
    {"VolumetricSun", SiteKind::Patch,
     "0F 85 ?? ?? ?? ?? 49 8B D9 4D 8B D1 8B CE", 0, "0F 85 05 10 00 00", "90 90 90 90 90 90"},
    {"SunMainBranch", SiteKind::Patch,
     "75 BE 44 89 4C 24 48 4C 89 44 24 40 4C 8B C0", 0, "75 BE", "90 90"},
    {"SunFlag", SiteKind::Patch,
     "0F 94 44 24 50 4C 8B 44 24 70 41 0F B7 0E 49 0F BA F0 18", 0, "0F 94 44 24 50", "C6 44 24 50 01"},
    {"SecondarySun", SiteKind::Patch,
     "75 2E 4C 89 54 24 30 48 8D 84 24 E0 00 00 00 48 89 74 24 28", 0, "75 2E", "90 90"},
};
// clang-format on
inline constexpr std::size_t kSiteCount = sizeof(kSites) / sizeof(kSites[0]);

// RipRead site: `mov rax, [rip+disp32]`, disp32 at +3, next instruction at +7.
inline constexpr std::size_t kRipReadDispOffset = 3;
inline constexpr std::size_t kRipReadNextOffset = 7;

// View record layout (0xA60 bytes, DS2.exe 1.10.89.0).
inline constexpr std::size_t kRecordSize = 0xA60;
inline constexpr std::size_t kRecordSizeOverride = 0x18;  // int32[2]; {0,0} = derive from the rect
inline constexpr std::size_t kRecordFrustum = 0x20;       // ViewFrustumInfo
inline constexpr std::size_t kRecordRect = 0x200;         // int32 {x0,y0,x1,y1}, current
inline constexpr std::size_t kRecordPrevRect = 0x210;     // int32 {x0,y0,x1,y1}, previous
inline constexpr std::size_t kRecordCamSnap = 0x430;      // what the GPU reads
inline constexpr std::size_t kRecordPrevCamSnap = 0x4C0;  // previous frame's CamSnap
inline constexpr std::size_t kCamSnapSize = 0x90;
inline constexpr std::size_t kRecordFlags = 0x898;     // int32, ORed into the set's flags
inline constexpr std::size_t kRecordViewIndex = 0x89C;  // int32
inline constexpr std::size_t kCameraStateBufferSize = 0x200;

// RenderSystem fields written each frame while two views are on (the source-set consumer's first
// argument is the RenderSystem; the AA resolve, jitter and DRS code read the same object).
inline constexpr std::size_t kRenderSystemAaMode = 0x90;    // int32; 0 = no anti-aliasing
inline constexpr std::size_t kRenderSystemDrsOn = 0x9C8;    // uint8; 0 = dynamic resolution off
inline constexpr std::size_t kRenderSystemDrsScale = 0x5D4;  // float; 1.0 = full resolution
inline constexpr std::size_t kRenderSystemDrsActiveScale = 0xA14;  // float; active DRS scale
inline constexpr std::size_t kRenderSystemTargetsDirty = 0xA78;    // uint8; 1 = rebuild target pool
inline constexpr std::size_t kVolCloudsHistoryOffset = 0x1750;     // VolCloudsMgr temporal history
inline constexpr std::size_t kVolCloudsHistorySize = 0xB0;
inline constexpr std::size_t kSsrDescWidthOffset = 0x240;          // float width in AMDSSRConstantDesc
inline constexpr std::size_t kScreenSpaceShadowViewCamOffset = 0x470;
inline constexpr std::size_t kScreenSpaceShadowC4FromMatOffset = 0xC0;
inline constexpr std::size_t kStencilHighlightAtlasWidthOffset = 0x20;
inline constexpr std::size_t kStencilHighlightAtlasHeightOffset = 0x24;
// PostProcessor feature bits cleared while two views are active (restored when flat):
// - 0x00006: temporal AA / sharpen sub-passes
// - 0x00008: full-screen lens-dirt / glare overlay (evaluates uv_norm.x in [1..2] on View 1)
// - 0x00040: BuildTonemapCB screen-space directional gradient (cb+0x40 / cb+0x184 bit 0x20)
// - 0x30000: radial vignette (0x10000) and chromatic aberration / lens distortion (0x20000)
inline constexpr std::uint32_t kPostMaskStereoClearBits = 0x3004EU;

/// Single-view frames to wait before passing two views. Two views from the very first scene frame
/// hung the game (cause unknown); the live probe waited 300.
inline constexpr std::uint64_t kWarmupFrames = 300;

/// The source set the consumer takes: {count, size, records, flags}.
struct ViewSet {
    std::int32_t count;
    std::int32_t size;
    std::uint8_t* records;
    std::int32_t flags;
    std::int32_t pad;
};
static_assert(sizeof(ViewSet) == 0x18);
static_assert(offsetof(ViewSet, records) == 0x08);
static_assert(offsetof(ViewSet, flags) == 0x10);

struct ViewRect {
    std::int32_t x0;
    std::int32_t y0;
    std::int32_t x1;
    std::int32_t y1;
};
static_assert(sizeof(ViewRect) == 16);

/// Splits `full` into an equal left and right half (midpoint exact for any even width, so
/// `fullW = 8 * k` with odd `k` never shifts the seam off `x = 1920`).
/// Returns false (and leaves the outputs alone) when the rect is too small to split.
[[nodiscard]] constexpr bool SplitSideBySide(const ViewRect& full, ViewRect& left,
                                             ViewRect& right) noexcept {
    const std::int32_t half = (full.x1 - full.x0) / 2;
    if (half <= 64 || full.y1 <= full.y0) {
        return false;
    }
    left = ViewRect{full.x0, full.y0, full.x0 + half, full.y1};
    right = ViewRect{full.x0 + half, full.y0, full.x1, full.y1};
    return true;
}

/// Computes normalized `{u0, v0, u1, v1}` source endpoints for `StencilHighlight::Render` Draw 1
/// from `vr` (`{x0, y0, x1, y1}`) and the bound source atlas dimensions `(atlas_w, atlas_h)`.
/// Neutral with one view (`x0 == y0 == 0` yields `{0, 0, w/atlas_w, h/atlas_h}`).
[[nodiscard]] constexpr bool StencilHighlightAtlasUv(const ViewRect& vr, std::int32_t atlas_w,
                                                     std::int32_t atlas_h,
                                                     float out_uv[4]) noexcept {
    if (atlas_w <= 0 || atlas_h <= 0 || vr.x1 <= vr.x0 || vr.y1 <= vr.y0) {
        return false;
    }
    const float inv_w = 1.0f / static_cast<float>(atlas_w);
    const float inv_h = 1.0f / static_cast<float>(atlas_h);
    out_uv[0] = static_cast<float>(vr.x0) * inv_w;
    out_uv[1] = static_cast<float>(vr.y0) * inv_h;
    out_uv[2] = static_cast<float>(vr.x1) * inv_w;
    out_uv[3] = static_cast<float>(vr.y1) * inv_h;
    return true;
}

/// One eye's frustum from the game's: the camera moves `eye_offset_m` (left eye negative) along
/// its right vector (`orientation.col0`), the horizontal frustum is halved around its centre (each
/// eye gets half the width), and it is shifted off-axis by `-eye_offset_m * near / convergence_m`
/// so both eyes meet at the convergence distance.
inline void OffsetEyeFrustum(decima::ViewFrustumInfo& vf, double eye_offset_m,
                             double convergence_m) noexcept {
    const decima::Vec3Pack& r = vf.world_transform.orientation.col0;
    vf.world_transform.position.x += static_cast<double>(r.x) * eye_offset_m;
    vf.world_transform.position.y += static_cast<double>(r.y) * eye_offset_m;
    vf.world_transform.position.z += static_cast<double>(r.z) * eye_offset_m;
    const float centre = 0.5f * (vf.left + vf.right);
    const float half_width = 0.25f * (vf.right - vf.left);
    const float shift =
        -static_cast<float>(eye_offset_m) * (vf.near_plane / static_cast<float>(convergence_m));
    vf.left = centre - half_width + shift;
    vf.right = centre + half_width + shift;
}

}  // namespace ds2sbs::two_views
