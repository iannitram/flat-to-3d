// SPDX-License-Identifier: GPL-3.0-only
// Flat to 3D — The Alters (`steam:1601570`) facts for one build of
// `TheAlters-Win64-Shipping.exe` (171,967,896 bytes), found by static research for #490.
// Offsets are RVAs from the module base, never absolute addresses.

#pragma once

#include <cstddef>
#include <cstdint>

namespace alters::facts {

inline constexpr const wchar_t* kExeName = L"TheAlters-Win64-Shipping.exe";

// PE header fields of this exact build (file version 5.5.4.0, `TheAlters-p9_main-CL-654395`).
// Any other exe is refused before anything in it is dereferenced.
inline constexpr std::uint32_t kTimeDateStamp = 0x34b63bf5;
inline constexpr std::uint32_t kSizeOfImage = 0xa7e9000;
inline constexpr std::uint32_t kCheckSum = 0x0a40f00e;

// GEngine (UEngine*) global. This is a fixed address for this build only: the research step
// under ruling 52 still owes a byte pattern for it. Before it is used, the proxy checks that
// it lies inside the module's .data section, and the stereo device behind it must carry a
// vtable whose slots 11 and 12 match the prologues below; otherwise nothing is changed.
inline constexpr std::uint32_t kGEngineRva = 0x9d26990;

// UEngine::StereoRenderingDevice (TSharedPtr<IStereoRendering>, thread-safe mode):
// {object*, FReferenceControllerBase*}.
inline constexpr std::size_t kEngineStereoDeviceOffset = 0xfa8;
inline constexpr std::size_t kEngineStereoControllerOffset = 0xfb0;

// FReferenceControllerBase: {vtable, int32 SharedReferenceCount, int32 WeakReferenceCount}.
// Checked against the release sequences in ULocalPlayer::GetProjectionData (lock xadd on +0x8,
// then vtable slot 0; lock xadd on +0xc, then vtable slot 1).
inline constexpr std::size_t kControllerSharedCountOffset = 0x8;
inline constexpr std::size_t kControllerWeakCountOffset = 0xc;

// ULocalPlayer::GetProjectionData entry (game thread, every frame, before slot 11). The proxy
// hooks it there; its first 18 bytes are checked before the hook is written.
inline constexpr std::uint32_t kGetProjectionDataRva = 0x3a38480;

// Return address of the CalculateStereoViewOffset call in ULocalPlayer::GetProjectionData
// (`call rbx`, bytes FF D3 just before it). There, the FRotator* argument points at
// FMinimalViewInfo.Rotation and the float at +0x18 is FMinimalViewInfo.FOV (inferred).
inline constexpr std::uint32_t kGetProjectionDataRetRva = 0x3a38905;
inline constexpr std::size_t kViewInfoFovOffsetFromRotation = 0x18;

// FFakeStereoRenderingDevice vtable RVA. The live object's vtable must be exactly this; the
// proxy then copies the vtable the object has.
inline constexpr std::uint32_t kFakeStereoVtableRva = 0x7fbd598;

// IStereoRendering slots replaced by the proxy.
inline constexpr std::size_t kSlotCalculateStereoViewOffset = 11;  // byte offset 0x58
inline constexpr std::size_t kSlotGetStereoProjectionMatrix = 12;  // byte offset 0x60
inline constexpr std::size_t kMinVtableSlots = 24;
inline constexpr std::size_t kMaxVtableSlots = 128;

// FFakeStereoRenderingDevice: float FOV (horizontal degrees) at +0x10, int32 width at +0x14,
// int32 height at +0x18 (the original slot 12 loads them with movss / movd + cvtdq2ps).
inline constexpr std::size_t kFakeDeviceFovOffset = 0x10;
inline constexpr std::size_t kFakeDeviceWidthOffset = 0x14;
inline constexpr std::size_t kFakeDeviceHeightOffset = 0x18;

// First bytes of the original slot functions in this build.
inline constexpr std::uint8_t kSlot11Prologue[] = {0x48, 0x8B, 0xC4, 0x48, 0x89, 0x68, 0x10, 0x48,
                                                   0x89, 0x70, 0x18, 0x57, 0x48, 0x83, 0xEC, 0x70};
inline constexpr std::uint8_t kSlot12Prologue[] = {0x48, 0x89, 0x5C, 0x24, 0x08, 0x57, 0x48, 0x83,
                                                   0xEC, 0x20, 0xF3, 0x0F, 0x10, 0x41, 0x10};

}  // namespace alters::facts
