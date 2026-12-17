/**
 * @file glacier_hooks.hpp
 * @brief Ruling-52 verified hook descriptors, `ZRenderVRDeviceDummy` vtable/field offsets,
 *        and RVA-first + unique `.text` masked byte-pattern resolver for *007 First Light*
 *        (`steam:3768760`, IO Interactive Glacier Engine, Direct3D 12).
 *
 * SPDX-License-Identifier: GPL-3.0-only
 *
 * Architectural Credits & Provenance:
 * - **Glacier `Retail/dinput8.dll` pattern-hook design**: Adapted from `OrfeasZ/ZKntSDK`
 *   (GPL-3.0-or-later) and `OrfeasZ/ZHMModSDK` (GPL-3.0) by OrfeasZ & contributors.
 * - **Independent Binary Verification (`FR`, `#288`, Ruling 52)**: Every RVA, struct byte
 *   offset, vtable slot offset, and masked `.text` byte signature in this header comes
 *   strictly from the 17 `verified` rows in `docs/hooks/3768760-007-first-light.md`
 *   on `007FirstLight.exe` v`1.4.1.0` (Steam build `27382578`, `66,101,640` bytes,
 *   SHA-256 `11825f3ef0821c8d527968caf129c7527c3e6f18c13aabd487df387678860e9e`).
 *   Zero `lead` rows or unverified Hitman 3 peer offsets appear anywhere in active code.
 */

#pragma once

#include <array>
#include <cstddef>
#include <cstdint>
#include <cstring>
#include <optional>
#include <string_view>
#include <vector>

namespace glaciersbs::hooks {

/**
 * @brief Target `007FirstLight.exe` binary metadata from `docs/hooks/3768760-007-first-light.md`.
 */
inline constexpr std::string_view kCheckedExeName = "007FirstLight.exe";
inline constexpr std::string_view kCheckedFileVersion = "1.4.1.0";
inline constexpr std::string_view kCheckedSteamBuildId = "27382578";
inline constexpr std::uint64_t kCheckedExeSizeBytes = 66101640ULL;
inline constexpr std::string_view kCheckedExeSha256 =
    "11825f3ef0821c8d527968caf129c7527c3e6f18c13aabd487df387678860e9e";

/** @brief Expected `.text` section RVA and virtual size on build `27382578`. */
inline constexpr std::size_t kCheckedTextRva = 0x1000;
inline constexpr std::size_t kCheckedTextSize = 0x2bc202c;

// ---------------------------------------------------------------------------
// Verified RVAs (strictly from `verified` rows in docs/hooks/3768760-007-first-light.md)
// ---------------------------------------------------------------------------

/** @brief Row 1 (verified): `ZRenderVRDeviceDummy` `.rdata` vtable, COL, and RTTI type descriptor. */
inline constexpr std::size_t kRvaDummyVtable = 0x2e7aa38;
inline constexpr std::size_t kRvaDummyCol = 0x3170f78;
inline constexpr std::size_t kRvaDummyTypeDesc = 0x3b05ab0;
inline constexpr std::string_view kDummyRttiName = ".?AVZRenderVRDeviceDummy@@";

/** @brief Row 1b (verified): `ZRenderVRDeviceBase` `.rdata` vtable and COL. */
inline constexpr std::size_t kRvaBaseVtable = 0x2e7ad38;
inline constexpr std::size_t kRvaBaseCol = 0x3170b90;
inline constexpr std::string_view kBaseRttiName = ".?AVZRenderVRDeviceBase@@";

/** @brief Row 2 (verified): `ZRenderVRDeviceDummy::Activate` (vtable slot 44, `+0x160`). */
inline constexpr std::size_t kRvaDummyActivate = 0xf12a00;

/** @brief Row 3 (verified): `ZRenderVRDeviceDummy::Deactivate` (vtable slot 45, `+0x168`). */
inline constexpr std::size_t kRvaDummyDeactivate = 0xf12ab0;

/** @brief Row 4 (verified): `ZRenderVRDeviceDummy::SetMode` (vtable slot 12, `+0x60`). */
inline constexpr std::size_t kRvaDummySetMode = 0xf116c0;

/** @brief Row 4 (verified): `ZRenderVRDeviceDummy::GetMode` (vtable slot 13, `+0x68`). */
inline constexpr std::size_t kRvaDummyGetMode = 0xf117e0;

/** @brief Row 2 & Row 4 (verified): `ZRenderVRDeviceDummy::GetViewCount` (vtable slot 14, `+0x70`). */
inline constexpr std::size_t kRvaDummyGetViewCount = 0xf117f0;

/** @brief Row 6 (verified): `ZRenderVRDeviceBase::GetIpd` (vtable slot 7, `+0x38`). */
inline constexpr std::size_t kRvaDummyGetIpd = 0xefa020;

/** @brief Row 7 (verified): `ZRenderVRDeviceDummy::IsHmdPresent` (vtable slot 61, `+0x1e8`). */
inline constexpr std::size_t kRvaDummyIsHmdPresent = 0xf12000;

/** @brief Row 9 (verified): `ZRenderDevice::GetVRDeviceDummy` (`mov rax, [rcx + 0x17cc8]; ret`). */
inline constexpr std::size_t kRvaRenderDeviceGetDummy = 0xe9f2d0;

/** @brief Row 10 (verified): `ZRenderDevice` start-up creator of `ZRenderVRDeviceDummy`. */
inline constexpr std::size_t kRvaRenderDeviceCreateDummy = 0xe9e49b;

/** @brief Row 11 (verified): `ZRenderVRDeviceDummy` constructor. */
inline constexpr std::size_t kRvaDummyCtor = 0xf11e00;

/** @brief Row 11b (verified): `ZRenderVRDeviceBase` constructor. */
inline constexpr std::size_t kRvaBaseCtor = 0xf0dab0;

/** @brief Row 12 (verified): VR device debug status formatter (vtable slot 42, `+0x150`). */
inline constexpr std::size_t kRvaDummyFormatLog = 0xf0eac0;

/** @brief Row 13 (verified): `GetApplicationOptionBool(const ZString&, bool)`. */
inline constexpr std::size_t kRvaGetApplicationOptionBool = 0x3cbb0;

/** @brief Row 14 (verified): `ZRenderDevice::Present` (engine-level D3D12 frame present). */
inline constexpr std::size_t kRvaRenderDevicePresent = 0xd3d710;

/** @brief Row 16 (verified): `SRenderCameraData` per-view camera constant receiver. */
inline constexpr std::size_t kRvaCameraDataReceiver = 0xfac760;

// ---------------------------------------------------------------------------
// Verified Object Field & Vtable Offsets (`docs/hooks/3768760-007-first-light.md`)
// ---------------------------------------------------------------------------

/** @brief Row 9 (verified): `ZRenderVRDeviceDummy*` qword inside `ZRenderDevice` (`+0x17cc8`). */
inline constexpr std::size_t kOffsetRenderDeviceDummyPtr = 0x17cc8;

/** @brief Row 10 (verified): Allocation size of `ZRenderVRDeviceDummy` (`0x790` bytes). */
inline constexpr std::size_t kDummyAllocationSize = 0x790;

/** @brief Row 6 (verified): Primary and secondary IPD floats in metres (`+0x10`, `+0x14`, default `0.0640f`). */
inline constexpr std::size_t kOffsetDummyIpdPrimaryM = 0x10;
inline constexpr std::size_t kOffsetDummyIpdSecondaryM = 0x14;
inline constexpr float kDefaultDummyIpdMetres = 0.0640f;

/** @brief Row 2 (verified): View-count dword (`+0x1e0`: `1` in flat/cinema, `2` in `stereo3d`). */
inline constexpr std::size_t kOffsetDummyViewCount = 0x1e0;

/** @brief Row 5 (verified): Rendering mode dword (`+0x298`: `0 = cinema`, `1 = stereo3d`). */
inline constexpr std::size_t kOffsetDummyMode = 0x298;
inline constexpr std::uint32_t kGlacierVrModeCinema = 0U;
inline constexpr std::uint32_t kGlacierVrModeStereo3D = 1U;

/** @brief Row 8 (verified): Active state byte (`+0x2ae`: set to `1` by `Activate`, `0` by `Deactivate`). */
inline constexpr std::size_t kOffsetDummyActiveByte = 0x2ae;

/** @brief Row 7 (verified): HMD-present gate byte (`+0x780`: must be `1` before calling `Activate`). */
inline constexpr std::size_t kOffsetDummyHmdPresentByte = 0x780;

/** @brief Verified `ZRenderVRDeviceDummy` vtable slot indices and byte offsets (`slot * 8`). */
inline constexpr std::size_t kVtableSlotGetIpd = 7;
inline constexpr std::size_t kVtableOffsetGetIpd = 0x38;

inline constexpr std::size_t kVtableSlotSetMode = 12;
inline constexpr std::size_t kVtableOffsetSetMode = 0x60;

inline constexpr std::size_t kVtableSlotGetMode = 13;
inline constexpr std::size_t kVtableOffsetGetMode = 0x68;

inline constexpr std::size_t kVtableSlotGetViewCount = 14;
inline constexpr std::size_t kVtableOffsetGetViewCount = 0x70;

inline constexpr std::size_t kVtableSlotFormatLog = 42;
inline constexpr std::size_t kVtableOffsetFormatLog = 0x150;

inline constexpr std::size_t kVtableSlotActivate = 44;
inline constexpr std::size_t kVtableOffsetActivate = 0x160;

inline constexpr std::size_t kVtableSlotDeactivate = 45;
inline constexpr std::size_t kVtableOffsetDeactivate = 0x168;

inline constexpr std::size_t kVtableSlotIsHmdPresent = 61;
inline constexpr std::size_t kVtableOffsetIsHmdPresent = 0x1e8;

static_assert(kVtableSlotGetIpd * 8 == kVtableOffsetGetIpd);
static_assert(kVtableSlotSetMode * 8 == kVtableOffsetSetMode);
static_assert(kVtableSlotGetMode * 8 == kVtableOffsetGetMode);
static_assert(kVtableSlotGetViewCount * 8 == kVtableOffsetGetViewCount);
static_assert(kVtableSlotFormatLog * 8 == kVtableOffsetFormatLog);
static_assert(kVtableSlotActivate * 8 == kVtableOffsetActivate);
static_assert(kVtableSlotDeactivate * 8 == kVtableOffsetDeactivate);
static_assert(kVtableSlotIsHmdPresent * 8 == kVtableOffsetIsHmdPresent);

/** @brief Row 16 (verified): Matrix/vector offsets read by `SRenderCameraData` receiver (`0xfac760`). */
inline constexpr std::size_t kOffsetCameraVec70 = 0x70;
inline constexpr std::size_t kOffsetCameraVec90 = 0x90;
inline constexpr std::size_t kOffsetCameraVecA0 = 0xa0;
inline constexpr std::size_t kOffsetCameraVecA8 = 0xa8;
inline constexpr std::size_t kOffsetCameraVecB0 = 0xb0;
inline constexpr std::size_t kOffsetCameraMatD0 = 0xd0;
inline constexpr std::size_t kOffsetCameraMatF0 = 0xf0;

// ---------------------------------------------------------------------------
// Verified Masked `.text` Byte Signatures (`count == 1` in `.text`)
// ---------------------------------------------------------------------------

/**
 * @brief Describes one verified executable signature and its expected RVA on build `27382578`.
 *
 * When `rva_matches_entry` is `true`, `pattern` describes the bytes directly at `rva` (so runtime
 * resolution checks `base + rva` first and falls back to a unique `.text` scan). When
 * `rva_matches_entry` is `false` (Row 1's `.rdata` vtable located via its unique RIP-relative
 * `lea rax, [rip + disp32]` store instruction inside `ZRenderVRDeviceDummy::ctor`), resolution
 * scans `.text` for `pattern` (`count == 1`) and resolves the RIP-relative target.
 */
struct HookSpec {
    std::string_view name;
    std::size_t rva;
    std::string_view pattern;
    bool rva_matches_entry;
};

/** @brief Row 1 (verified): Unique `.text` store of `ZRenderVRDeviceDummy` vtable (`lea rax, [rip+disp32]`). */
inline constexpr HookSpec kSpecDummyVtableStore{
    "ZRenderVRDeviceDummy::vtable_store",
    kRvaDummyVtable,
    "48 8D 05 ?? ?? ?? ?? C6 83 80 07 00 00 00 48 89 03",
    false,
};

/** @brief Row 2 (verified): `ZRenderVRDeviceDummy::Activate` (vtable slot 44). */
inline constexpr HookSpec kSpecDummyActivate{
    "ZRenderVRDeviceDummy::Activate",
    kRvaDummyActivate,
    "40 53 48 83 EC 20 48 8B 01 48 8B D9 FF 90 E8 01",
    true,
};

/** @brief Row 3 (verified): `ZRenderVRDeviceDummy::Deactivate` (vtable slot 45). */
inline constexpr HookSpec kSpecDummyDeactivate{
    "ZRenderVRDeviceDummy::Deactivate",
    kRvaDummyDeactivate,
    "40 53 48 83 EC 20 48 8B D9 E8 ?? ?? ?? ?? C6 83 AE",
    true,
};

/** @brief Row 4 (verified): `ZRenderVRDeviceDummy::SetMode` (vtable slot 12). */
inline constexpr HookSpec kSpecDummySetMode{
    "ZRenderVRDeviceDummy::SetMode",
    kRvaDummySetMode,
    "48 89 5C 24 08 48 89 6C 24 10 48 89 74 24 18 57 48 83 EC 20 48 8B D9 41 0F B6 E8",
    true,
};

/** @brief Row 4 (verified): `ZRenderVRDeviceDummy::GetMode` (vtable slot 13). */
inline constexpr HookSpec kSpecDummyGetMode{
    "ZRenderVRDeviceDummy::GetMode",
    kRvaDummyGetMode,
    "8B 81 98 02 00 00 C3",
    true,
};

/** @brief Row 6 (verified): `ZRenderVRDeviceBase::GetIpd` (vtable slot 7). */
inline constexpr HookSpec kSpecDummyGetIpd{
    "ZRenderVRDeviceBase::GetIpd",
    kRvaDummyGetIpd,
    "C5 FA 10 41 10 C3",
    true,
};

/** @brief Row 7 (verified): `ZRenderVRDeviceDummy::IsHmdPresent` (vtable slot 61). */
inline constexpr HookSpec kSpecDummyIsHmdPresent{
    "ZRenderVRDeviceDummy::IsHmdPresent",
    kRvaDummyIsHmdPresent,
    "0F B6 81 80 07 00 00 C3",
    true,
};

/** @brief Row 9 (verified): `ZRenderDevice::GetVRDeviceDummy` (`+0x17cc8` getter). */
inline constexpr HookSpec kSpecRenderDeviceGetDummy{
    "ZRenderDevice::GetVRDeviceDummy",
    kRvaRenderDeviceGetDummy,
    "48 8B 81 C8 7C 01 00 C3",
    true,
};

/** @brief Row 10 (verified): `ZRenderDevice` creator of `ZRenderVRDeviceDummy`. */
inline constexpr HookSpec kSpecRenderDeviceCreateDummy{
    "ZRenderDevice::CreateVRDeviceDummy",
    kRvaRenderDeviceCreateDummy,
    "BA 90 07 00 00 48 8B 48 10 48 8B 01 FF 50 38",
    false,
};

/** @brief Row 11 (verified): `ZRenderVRDeviceDummy` constructor. */
inline constexpr HookSpec kSpecDummyCtor{
    "ZRenderVRDeviceDummy::ctor",
    kRvaDummyCtor,
    "48 89 5C 24 10 57 48 83 EC 40 48 8B D9 E8 ?? ?? ?? ?? 48 8D",
    true,
};

/** @brief Row 11b (verified): `ZRenderVRDeviceBase` constructor. */
inline constexpr HookSpec kSpecBaseCtor{
    "ZRenderVRDeviceBase::ctor",
    kRvaBaseCtor,
    "48 89 5C 24 10 48 89 74 24 18 48 89 7C 24 20 55 41 56 41 57 48 8B EC 48 81 EC 80 00 00 00 C7",
    true,
};

/** @brief Row 12 (verified): VR device status log formatter. */
inline constexpr HookSpec kSpecDummyFormatLog{
    "ZRenderVRDeviceBase::FormatLog",
    kRvaDummyFormatLog,
    "48 89 5C 24 08 48 89 74 24 10 48 89 7C 24 18 55 41 54 41 55 41 56 41 57 48 8D 6C 24 D0",
    true,
};

/** @brief Row 13 (verified): `GetApplicationOptionBool(const ZString&, bool)`. */
inline constexpr HookSpec kSpecGetApplicationOptionBool{
    "GetApplicationOptionBool",
    kRvaGetApplicationOptionBool,
    "48 89 5C 24 08 57 48 83 EC 30 0F B6 FA 48 8B D9 E8 ?? ?? ?? ?? 48 8B D3",
    true,
};

/** @brief Row 14 (verified): `ZRenderDevice::Present`. */
inline constexpr HookSpec kSpecRenderDevicePresent{
    "ZRenderDevice::Present",
    kRvaRenderDevicePresent,
    "40 53 56 57 41 54 41 55 41 57 48 81 EC B8",
    true,
};

/** @brief Row 16 (verified): `SRenderCameraData` per-view receiver. */
inline constexpr HookSpec kSpecCameraDataReceiver{
    "SRenderCameraData_Receiver",
    kRvaCameraDataReceiver,
    "48 8B C4 48 89 70 10 57 48 81 EC ?? ?? ?? ?? 80 3D",
    true,
};

// ---------------------------------------------------------------------------
// Stereo render gates (#294 live gates step; build 27382578 map rows 18 to 37)
// ---------------------------------------------------------------------------

/** @brief Row 18: `ZRenderManager::RenderViewports` entry (`rcx` = render manager). */
inline constexpr std::size_t kRvaRenderViewports = 0xea2c00;
/** @brief Row 19: stereo camera check inside RenderViewports; its first slot 33 call returns to `0xea32bc`. */
inline constexpr std::size_t kRvaRvStereoCamCheck = 0xea3283;
inline constexpr std::size_t kRvaRvSlot33FirstCallRet = 0xea32bc;
/** @brief Row 20: RenderViewports device-type trap (`slot1() != 2` clears the bind flag). */
inline constexpr std::size_t kRvaRvDeviceTypeTrap = 0xea4379;
/** @brief Row 20: RenderViewports scene setup call to `0xefa600`, return address `0xea448e`. */
inline constexpr std::size_t kRvaRvSceneSetupCallRet = 0xea448e;
/** @brief Row 21: scene view setup (`RenderTraverseRGN` dest/view-count setup) entry; arg 9 is the bind flag. */
inline constexpr std::size_t kRvaSceneViewSetup = 0xefa600;
/** @brief Row 22: per-view constant-buffer builder `0xd78f10` (`rcx` = ZRenderView); called from `0xefaa90`, return `0xefb22f`. */
inline constexpr std::size_t kRvaViewCbBuild = 0xd78f10;
inline constexpr std::size_t kRvaViewCbBuildRetInViewMatrices = 0xefb22f;
/** @brief Row 28: view-matrix function `0xefaa90` (`rcx` = ZRenderView, `rdx` = camera node); RenderViewports calls it
 *         at `0xea3573` (return `0xea3578`) before the scene view setup, so the view count must be 2 already there. */
inline constexpr std::size_t kRvaViewMatrices = 0xefaa90;
inline constexpr std::size_t kRvaRvViewMatricesCallRet = 0xea3578;
/** @brief Row 29: scene traversal entry `0xefa150`, called only from the scene view setup (at `0xefa7da`, return `0xefa7df`)
 *         after it wrote the view's dest fields; it reaches `RenderTraverseCamera` `0xefba30` (via `0xefa4a0`). Arg 5 = ZRenderView. */
inline constexpr std::size_t kRvaSceneTraverse = 0xefa150;
inline constexpr std::size_t kRvaSceneTraverseCallRet = 0xefa7df;
/** @brief Row 23: read of the reprojection sub-frame count global (`mov ebx, [rip+disp32]`). */
inline constexpr std::size_t kRvaSubFrameCountRead = 0xea2e76;
inline constexpr std::size_t kRvaSubFrameCountGlobal = 0x6833c50;
/** @brief Row 24: Eye-1 view gate (`mov rcx, [rip+disp32]` loads the render device global). */
inline constexpr std::size_t kRvaEye1ViewGate = 0xefad3c;
inline constexpr std::size_t kRvaRenderDeviceGlobal = 0x64c5128;
inline constexpr std::size_t kRvaVrDeviceGlobal = 0x64c5148;
inline constexpr std::size_t kRvaRenderManagerSingleton = 0x64ad480;
/** @brief Row 25: `ZRenderVRDeviceBase` slot 33 (`GetRenderCameraNode(eye)`) and slot 1 (`GetDeviceType`). */
inline constexpr std::size_t kRvaVrSlot33 = 0xefa030;
inline constexpr std::size_t kVtableSlotRenderCameraNode = 33;
inline constexpr std::size_t kVtableOffsetRenderCameraNode = 0x108;
static_assert(kVtableSlotRenderCameraNode * 8 == kVtableOffsetRenderCameraNode);

/** @brief Row 26: field offsets used by the gate steps. */
inline constexpr std::size_t kOffsetRenderManagerRenderDevice = 0x17ca8;
inline constexpr std::size_t kOffsetRenderDeviceStereoGate = 0x4c;
inline constexpr std::size_t kOffsetVrMultiViewQuad = 0x2ab;
inline constexpr std::size_t kOffsetVrDeviceType = 0x464;
inline constexpr std::size_t kOffsetVrStateMachine = 0x468;
inline constexpr std::size_t kOffsetVrSwapChain = 0x200;
inline constexpr std::size_t kOffsetVrSwapChainIndex = 0x784;
inline constexpr std::size_t kOffsetVrCameraNodes = 0x1f0;
inline constexpr std::size_t kOffsetCameraStereoFlags = 0x2cc;
inline constexpr std::size_t kOffsetCameraKind = 0x2e;
inline constexpr std::size_t kOffsetSwapChainTextures = 0x10;
inline constexpr std::size_t kOffsetSwapChainArrayRtvs = 0x20;
inline constexpr std::size_t kOffsetSwapChainArraySrvs = 0x40;
inline constexpr std::size_t kOffsetSwapChainSlice1Srvs = 0x50;
inline constexpr std::size_t kOffsetViewTexture = 0x28;
inline constexpr std::size_t kOffsetTextureWidth = 0x38;
inline constexpr std::size_t kOffsetTextureHeight = 0x3c;
inline constexpr std::size_t kOffsetTextureArraySize = 0x52;
/** @brief Row 27: ZRenderView fields: dest RTV, size, view count, and the per-eye matrices. */
inline constexpr std::size_t kOffsetRenderViewDestRtv = 0x70;
inline constexpr std::size_t kOffsetRenderViewWidth = 0x88;
inline constexpr std::size_t kOffsetRenderViewHeight = 0x8c;
inline constexpr std::size_t kOffsetRenderViewViewCount = 0x90;
inline constexpr std::size_t kOffsetRenderViewWorldEye0 = 0xdf0;
inline constexpr std::size_t kOffsetRenderViewWorldEye1 = 0xe30;
inline constexpr std::size_t kOffsetRenderViewMatE70 = 0xe70;
inline constexpr std::size_t kOffsetRenderViewMatEb0 = 0xeb0;
inline constexpr std::size_t kOffsetRenderViewViewEye0 = 0xef0;
inline constexpr std::size_t kOffsetRenderViewViewEye1 = 0xf30;
inline constexpr std::size_t kOffsetRenderViewMatF70 = 0xf70;
inline constexpr std::size_t kOffsetRenderViewMatFb0 = 0xfb0;
inline constexpr std::size_t kOffsetRenderViewProjEye0 = 0xff0;
inline constexpr std::size_t kOffsetRenderViewProjEye1 = 0x1030;

inline constexpr HookSpec kSpecRenderViewports{
    "ZRenderManager::RenderViewports",
    kRvaRenderViewports,
    "48 89 54 24 10 48 89 4C 24 08 41 54 41 56 41 57 48 81 EC B0 02 00 00 4C 8B E1 4C 8B F2",
    true,
};
inline constexpr HookSpec kSpecRvStereoCamCheck{
    "RenderViewports stereo camera check",
    kRvaRvStereoCamCheck,
    "49 8D 9C 24 C8 7C 01 00 80 78 4C 00 0F 84 ?? ?? ?? ?? 48 8B 0B",
    true,
};
inline constexpr HookSpec kSpecRvDeviceTypeTrap{
    "RenderViewports device-type trap",
    kRvaRvDeviceTypeTrap,
    "48 8B 86 A8 7C 01 00 80 78 4C 00 74 72 48 8B 9E C8 7C 01 00",
    true,
};
inline constexpr HookSpec kSpecSceneViewSetup{
    "SceneViewSetup (0xefa600)",
    kRvaSceneViewSetup,
    "40 53 55 48 83 EC 58 48 8B D9 49 8B 48 58 4D 8B D1",
    true,
};
inline constexpr HookSpec kSpecViewCbBuild{
    "ViewConstantBufferBuild (0xd78f10)",
    kRvaViewCbBuild,
    "40 53 48 81 EC 20 0D 00 00 44 8B 89 8C 00 00 00 48 8D 54 24 20",
    true,
};
inline constexpr HookSpec kSpecViewMatrices{
    "ViewMatrices (0xefaa90)",
    kRvaViewMatrices,
    "48 8B C4 48 89 58 08 57 48 81 EC C0 02 00 00 C5 FC 10 42 30",
    true,
};
inline constexpr HookSpec kSpecSceneTraverse{
    "SceneTraverse (0xefa150)",
    kRvaSceneTraverse,
    "48 89 5C 24 10 48 89 74 24 18 48 89 7C 24 20 55 41 56 41 57 48 8B EC 48 83 EC 70 48 8B D9 4D 8B F9",
    true,
};
/** @brief Row 30: frame graph execute `0xe1faa0` (called by RenderViewports at `0xea4547`) and
 *         `ZRenderVRDeviceBase::RenderMirrorTexture` `0xf0f8b0` (called at `0xea4776`); trace hooks only. */
inline constexpr std::size_t kRvaFrameGraphExecute = 0xe1faa0;
inline constexpr std::size_t kRvaRenderMirrorTexture = 0xf0f8b0;
inline constexpr HookSpec kSpecFrameGraphExecute{
    "FrameGraphExecute (0xe1faa0)",
    kRvaFrameGraphExecute,
    "48 89 5C 24 08 48 89 6C 24 10 48 89 74 24 18 57 48 83 EC 20 48 8B B1 00 04 00 00 48 8B D9",
    true,
};
inline constexpr HookSpec kSpecRenderMirrorTexture{
    "ZRenderVRDeviceBase::RenderMirrorTexture",
    kRvaRenderMirrorTexture,
    "48 8B C4 44 88 48 20 4C 89 40 18 41 55",
    true,
};
/** @brief Row 31: frame graph step `0xe1d180` (RenderViewports sets the graph state to 2 and calls it at `0xea4523`,
 *         then state 3 and `0xe28e40`, then the execute `0xe1faa0`); trace hook only. */
inline constexpr std::size_t kRvaFrameGraphStep2 = 0xe1d180;
inline constexpr HookSpec kSpecFrameGraphStep2{
    "FrameGraphStep2 (0xe1d180)",
    kRvaFrameGraphStep2,
    "48 89 4C 24 08 55 53 56 57 41 54 41 55 41 56 41 57 48 8B EC 48 83 EC 78 4C 8B E1 45",
    true,
};
/** @brief Row 32: render-target layout lookup `0xd2e180` (bound RTV formats at state `+0x20..+0x58`, DSV at
 *         `+0x60`, view word `+0x10` = DXGI format, 7 bits per slot) and its not-found `int3` at `0xd2e305`. */
inline constexpr std::size_t kRvaRtLayoutLookup = 0xd2e180;
inline constexpr std::size_t kRvaRtLayoutAssert = 0xd2e305;
/** @brief Row 33: camera world transform `0xda2530` (`rcx` = camera node): entry `[[0x5e28808] + (cam +0x20)*64]`,
 *         rotation quaternion at `+0x8`, position at `+0x18`, `+0x1c`, `+0x20`. */
inline constexpr std::size_t kRvaCameraWorldTransform = 0xda2530;
inline constexpr std::size_t kRvaSpatialTablePtr = 0x5e28808;
inline constexpr std::size_t kOffsetCameraSpatialIndex = 0x20;
inline constexpr std::size_t kOffsetSpatialQuat = 0x8;
inline constexpr std::size_t kOffsetSpatialPos = 0x18;
inline constexpr HookSpec kSpecCameraWorldTransform{
    "CameraWorldTransform (0xda2530)",
    kRvaCameraWorldTransform,
    "4C 8B DC 48 81 EC B8 00 00 00 48 8B 05 ?? ?? ?? ?? 4C 8B D1 4C 63 49 20",
    true,
};
/** @brief Row 34: `ZDummySwapChain` vtable (`.?AVZDummySwapChain@@`, COL `0x3170f28`); slot 10 `0xf13630` copies a
 *         0x30-byte description to `+0x70` (width `+0x0`, height `+0x4`), slot 9 `0xf12f10` creates from it. */
inline constexpr std::size_t kRvaDummySwapChainVtable = 0x2e7a9d0;
inline constexpr std::size_t kRvaSwapChainSetDesc = 0xf13630;
inline constexpr std::size_t kVtableSlotSwapChainSetDesc = 10;
/** @brief Row 35: camera node projection matrix (row-vector 4x4, read by `0xefaa90` from `rdx + 0x30`). */
inline constexpr std::size_t kOffsetCameraProjection = 0x30;
/** @brief Row 36: ZRenderView byte `+0xab`: when set, `0xefaa90` skips camera `+0x210` (prev-world source). */
inline constexpr std::size_t kOffsetRenderViewAb = 0xab;
inline constexpr HookSpec kSpecSubFrameCountRead{
    "RenderViewports sub-frame count read",
    kRvaSubFrameCountRead,
    "8B 1D ?? ?? ?? ?? 4C 8B 84 24 A8 00 00 00 49 8B 8C 24 F8 25 02 00",
    true,
};
inline constexpr HookSpec kSpecEye1ViewGate{
    "Eye-1 view gate",
    kRvaEye1ViewGate,
    "48 8B 0D ?? ?? ?? ?? 80 79 4C 00 0F 84 ?? ?? ?? ?? 48 8B 89 10 07 00 00",
    true,
};
inline constexpr HookSpec kSpecVrSlot33{
    "ZRenderVRDeviceBase::GetRenderCameraNode (slot 33)",
    kRvaVrSlot33,
    "48 63 C2 48 8B 84 C1 F0 01 00 00 C3",
    true,
};

// ---------------------------------------------------------------------------
// Portable Masked Byte-Pattern Scanner & RVA-First / `.text`-Fallback Resolver
// ---------------------------------------------------------------------------

/** @brief Single byte or `??` wildcard token in a masked `.text` pattern. */
struct MaskedByte {
    std::uint8_t value = 0;
    bool wildcard = false;
};

/** @brief Read-only view of a loaded PE64 module image and its `.text` section. */
struct ImageView {
    const std::uint8_t* image_base = nullptr;
    std::size_t image_size = 0;
    const std::uint8_t* text_data = nullptr;
    std::size_t text_rva = 0;
    std::size_t text_size = 0;
};

/** @brief Provenance classification for a resolved Glacier hook point. */
enum class ResolutionKind : std::uint8_t {
    Unmatched = 0,
    RvaVerified = 1,
    TextPatternScan = 2,
};

/** @brief Outcome of resolving one [`HookSpec`] against a loaded PE64 module image. */
struct ResolvedHook {
    ResolutionKind kind = ResolutionKind::Unmatched;
    std::uintptr_t address = 0;
    std::size_t rva = 0;
    std::size_t text_matches = 0;

    [[nodiscard]] constexpr bool ok() const noexcept {
        return kind != ResolutionKind::Unmatched && address != 0;
    }
};

/** @brief Resolved table of all runtime hook targets required by the Glacier stereo plugin. */
struct ResolvedGlacierHooks {
    ResolvedHook render_device_present{};
    ResolvedHook camera_data_receiver{};
    ResolvedHook get_app_option_bool{};
    ResolvedHook dummy_vtable{};
    ResolvedHook dummy_activate{};
    ResolvedHook dummy_deactivate{};
    ResolvedHook dummy_set_mode{};
    ResolvedHook dummy_get_mode{};
    ResolvedHook dummy_get_ipd{};
    ResolvedHook dummy_is_hmd_present{};
    ResolvedHook dummy_ctor{};
    ResolvedHook render_device_get_dummy{};
};

[[nodiscard]] constexpr int HexNibble(char c) noexcept {
    if (c >= '0' && c <= '9') return c - '0';
    if (c >= 'a' && c <= 'f') return 10 + (c - 'a');
    if (c >= 'A' && c <= 'F') return 10 + (c - 'A');
    return -1;
}

/**
 * @brief Parses a space-delimited hex byte signature supporting `?` and `??` wildcards.
 */
[[nodiscard]] inline std::optional<std::vector<MaskedByte>> ParsePattern(
    std::string_view pattern) {
    std::vector<MaskedByte> out;
    std::size_t i = 0;
    while (i < pattern.size()) {
        while (i < pattern.size() &&
               (pattern[i] == ' ' || pattern[i] == '\t' || pattern[i] == '\r' ||
                pattern[i] == '\n')) {
            ++i;
        }
        if (i >= pattern.size()) break;

        const std::size_t start = i;
        while (i < pattern.size() && pattern[i] != ' ' && pattern[i] != '\t' &&
               pattern[i] != '\r' && pattern[i] != '\n') {
            ++i;
        }
        const std::string_view tok = pattern.substr(start, i - start);
        if (tok == "?" || tok == "??") {
            out.push_back(MaskedByte{0, true});
            continue;
        }
        if (tok.size() != 2) {
            return std::nullopt;
        }
        const int hi = HexNibble(tok[0]);
        const int lo = HexNibble(tok[1]);
        if (hi < 0 || lo < 0) {
            return std::nullopt;
        }
        out.push_back(MaskedByte{static_cast<std::uint8_t>((hi << 4) | lo), false});
    }
    if (out.empty()) {
        return std::nullopt;
    }
    return out;
}

/**
 * @brief Checks whether `bytes[0..pat.size())` matches `pat`.
 */
[[nodiscard]] inline bool MatchesAt(const std::uint8_t* bytes,
                                    const std::vector<MaskedByte>& pat) noexcept {
    for (std::size_t k = 0; k < pat.size(); ++k) {
        if (!pat[k].wildcard && bytes[k] != pat[k].value) {
            return false;
        }
    }
    return true;
}

/**
 * @brief Resolves a 32-bit signed RIP-relative target from an instruction at `instr_addr`:
 *        `target = instr_addr + next_rip_offset + *(int32_t*)(instr_addr + disp_offset)`.
 */
[[nodiscard]] inline std::uintptr_t ResolveRipRelative(std::uintptr_t instr_addr,
                                                       std::size_t disp_offset,
                                                       std::size_t next_rip_offset) noexcept {
    std::int32_t disp = 0;
    std::memcpy(&disp, reinterpret_cast<const void*>(instr_addr + disp_offset), sizeof(disp));
    return static_cast<std::uintptr_t>(static_cast<std::intptr_t>(instr_addr + next_rip_offset) +
                                       static_cast<std::intptr_t>(disp));
}

/**
 * @brief Resolves a [`HookSpec`] under Ruling 52:
 *        1. When `spec.rva_matches_entry` is true and `spec.rva` lies inside `.text`, checks the
 *           byte signature directly at `image.image_base + spec.rva` first (`RvaVerified`).
 *        2. Otherwise scans `image.text_data` in full and requires an exact unique match
 *           (`count == 1`, `TextPatternScan`).
 *        3. If `count != 1`, returns `ResolutionKind::Unmatched` so the plugin logs a refusal and
 *           leaves the game running flat.
 */
[[nodiscard]] inline ResolvedHook ResolveHookSpec(const ImageView& image, const HookSpec& spec) {
    ResolvedHook out{};
    const auto parsed = ParsePattern(spec.pattern);
    if (!parsed.has_value() || image.image_base == nullptr || image.text_data == nullptr ||
        image.text_size == 0) {
        return out;
    }
    const auto& pat = *parsed;

    if (spec.rva_matches_entry && spec.rva >= image.text_rva &&
        spec.rva + pat.size() <= image.text_rva + image.text_size &&
        spec.rva + pat.size() <= image.image_size) {
        const std::uint8_t* candidate = image.image_base + spec.rva;
        if (MatchesAt(candidate, pat)) {
            out.kind = ResolutionKind::RvaVerified;
            out.address = reinterpret_cast<std::uintptr_t>(candidate);
            out.rva = spec.rva;
            out.text_matches = 1;
            return out;
        }
    }

    if (pat.size() > image.text_size) {
        return out;
    }

    const std::size_t limit = image.text_size - pat.size();
    std::size_t first_pos = 0;
    std::size_t count = 0;
    for (std::size_t pos = 0; pos <= limit; ++pos) {
        if (MatchesAt(image.text_data + pos, pat)) {
            if (count == 0) {
                first_pos = pos;
            }
            ++count;
        }
    }

    out.text_matches = count;
    if (count != 1) {
        return out;
    }

    const std::uintptr_t match_addr = reinterpret_cast<std::uintptr_t>(image.text_data + first_pos);
    const std::size_t match_rva = image.text_rva + first_pos;

    if (&spec == &kSpecDummyVtableStore || spec.name == kSpecDummyVtableStore.name) {
        // `48 8D 05 <disp32>` (`lea rax, [rip + disp32]`): disp32 at +3, next RIP at +7.
        const std::uintptr_t vtbl_addr = ResolveRipRelative(match_addr, 3, 7);
        const auto base_addr = reinterpret_cast<std::uintptr_t>(image.image_base);
        if (vtbl_addr < base_addr || vtbl_addr >= base_addr + image.image_size) {
            return ResolvedHook{};
        }
        out.address = vtbl_addr;
        out.rva = static_cast<std::size_t>(vtbl_addr - base_addr);
        out.kind = (out.rva == spec.rva) ? ResolutionKind::RvaVerified
                                         : ResolutionKind::TextPatternScan;
        return out;
    }

    out.kind = ResolutionKind::TextPatternScan;
    out.address = match_addr;
    out.rva = match_rva;
    return out;
}

}  // namespace glaciersbs::hooks
