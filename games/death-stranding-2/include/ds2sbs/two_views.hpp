// SPDX-License-Identifier: GPL-3.0-only
// Flat to 3D — Death Stranding 2 (`steam:3280350`) two real views in one frame (#446, ruling 78).
//
// The game's RenderSystem takes a set of view records each frame. With one record (flat play) the
// DLL passes a set of two: the game's record, and a copy marked as view 1. Each record gets half of
// the screen rect and its own eye camera, so the game draws both eyes side by side in one frame.
//
// Every code site below is found by a masked byte pattern that must match exactly once in `.text`
// (ruling 52). If one does not, the DLL changes nothing and the game runs flat. All sites are
// written at process start (static load, before any game thread exists). The 40 patches are
// neutral with one view: each only changes what happens when a view's index differs from the main
// view index, and with one view (index 0, main 0) it never does. The table and the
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
    // UI per eye: RenderSystem UI composite pass (rs, ctx, scene, ui, mode, scaled, aa, flag).
    {"UiComposite", SiteKind::Hook,
     "4C 89 44 24 18 55 56 57 41 54 41 56 41 57 48 81 EC 88 00 00 00", 0,
     "4C 89 44 24 18 55 56 57 41 54 41 56 41 57 48 81 EC 88 00 00 00", ""},
    // #530: PostProcessor final tonemap (this, size_opt, view_rec, unused, cb_1a0).
    {"FinalTonemap", SiteKind::Hook,
     "48 8B C4 53 48 81 EC 70 02 00 00 C5 7A 2C 91 D4 09 00 00", 0,
     "48 8B C4 53 48 81 EC 70 02 00 00 C5 7A 2C 91 D4 09 00 00", ""},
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
    // Lighting: PrioritizeLights loops over the job's view count, not the main-view index.
    {"PrioritizeLightsViewLoop", SiteKind::Patch,
     "48 63 35 ?? ?? ?? ?? 4C 8D 3D ?? ?? ?? ?? 33 DB 89 75 9F", 0,
     "48 63 35 5C 5D C6 03", "48 63 32 48 FF CE 90"},
    // Full grading for view 1: ApplyColorize takes the main-view branch.
    {"ApplyColorizeMainView", SiteKind::Patch,
     "3B F2 75 04 33 C9 EB 05 B9 01 00 00 00", 2, "75 04", "90 90"},
    // Full quality for view 1: gates that give non-main views the mirror-view path.
    {"WaterSurfaceDepth", SiteKind::Patch,
     "0F 85 ?? ?? ?? ?? 48 8B 3D ?? ?? ?? ?? 8B DE 83 E3 03", 0, "0F 85 ED 00 00 00", "90 90 90 90 90 90"},
    {"VolumeLightAmount", SiteKind::Patch,
     "0F 85 ?? ?? ?? ?? 4C 8B 3D ?? ?? ?? ?? 8B DF 83 E3 03", 0, "0F 85 19 03 00 00", "90 90 90 90 90 90"},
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
    {"GBufferFinalizeNoFallthrough", SiteKind::Patch,
     "80 3D ?? ?? ?? ?? 00 75 0E 4C 8B C6 48 8B D3 49 8B CE", 7, "75 0E", "EB 0E"},
    // #530: Half-res GBuffer downscale (0x24fd8f0) dispatches from (0,0) with w = x1 - x0,
    // leaving View 1's [x0/2..x1/2) unwritten; NOP `sub eax, [r9+0x200]` so it covers [0..x1/2).
    {"GBufferDownscaleFullWidth", SiteKind::Patch,
     "41 8B 81 08 02 00 00 48 8B FA 41 2B 81 00 02 00 00 48 8B D9", 10,
     "41 2B 81 00 02 00 00", "90 90 90 90 90 90 90"},
    {"SsaoJob", SiteKind::Patch,
     "0F 84 ?? ?? ?? ?? E8 ?? ?? ?? ?? 48 85 C0 0F 84 ?? ?? ?? ?? E8 ?? ?? ?? ?? 80 78 62 00", 0, "0F 84 88 00 00 00", "E9 89 00 00 00 90"},
    {"SsaoMainPath", SiteKind::Patch,
     "0F 95 C3 88 5C 24 68 E8 ?? ?? ?? ?? 48 85 C0", 0, "0F 95 C3", "30 DB 90"},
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
    {"ForwardDrawMainPath", SiteKind::Patch,
     "75 39 8B 53 20 8D 0C 89 48 8B 05 ?? ?? ?? ??", 0, "75 39", "90 90"},
    {"ForwardRealSrv", SiteKind::Patch,
     "74 36 48 8D 0D ?? ?? ?? ?? E8 ?? ?? ?? ?? C6 84 24 9C 00 00 00 00", 0, "74 36", "EB 36"},
    {"ForwardMode", SiteKind::Patch,
     "41 0F 44 C7 89 44 24 28 48 89 7C 24 20 E8 ?? ?? ?? ??", 0, "41 0F 44 C7", "44 89 F8 90"},
    {"ForwardMaterialBind", SiteKind::Patch,
     "0F 85 ?? ?? ?? ?? 8B 17 8B C2 C1 E8 0E", 0, "0F 85 C0 00 00 00", "90 90 90 90 90 90"},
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
