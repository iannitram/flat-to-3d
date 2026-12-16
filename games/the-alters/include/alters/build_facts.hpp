// SPDX-License-Identifier: GPL-3.0-only
// Flat to 3D — The Alters (`steam:1601570`) facts for one build of
// `TheAlters-Win64-Shipping.exe` (171,967,896 bytes), found by static research for #490.
// Offsets are RVAs from the module base, never absolute addresses.

#pragma once

#include <cstddef>
#include <cstdint>

namespace alters::facts {

inline constexpr const wchar_t* kExeName = L"TheAlters-Win64-Shipping.exe";

// GEngine (UEngine*) global. This is a fixed address for this build only: the research step
// under ruling 52 still owes a byte pattern for it. Before it is used, the proxy checks that
// it lies inside the module's .data section, and the stereo device behind it must carry a
// vtable whose slots 11 and 12 match the prologues below; otherwise nothing is changed.
inline constexpr std::uint32_t kGEngineRva = 0x9d26990;

// UEngine::StereoRenderingDevice (TSharedPtr<IStereoRendering>): the object pointer.
inline constexpr std::size_t kEngineStereoDeviceOffset = 0xfa8;

// Return address of the CalculateStereoViewOffset call in ULocalPlayer::GetProjectionData
// (`call rbx`, bytes FF D3 just before it). There, the FRotator* argument points at
// FMinimalViewInfo.Rotation and the float at +0x18 is FMinimalViewInfo.FOV (inferred).
inline constexpr std::uint32_t kGetProjectionDataRetRva = 0x3a38905;
inline constexpr std::size_t kViewInfoFovOffsetFromRotation = 0x18;

// Expected vtable RVA of FFakeStereoRenderingDevice, used only for a log line. The proxy
// copies the vtable the live object has.
inline constexpr std::uint32_t kExpectedFakeStereoVtableRva = 0x7fbd598;

// IStereoRendering slots replaced by the proxy.
inline constexpr std::size_t kSlotCalculateStereoViewOffset = 11;  // byte offset 0x58
inline constexpr std::size_t kSlotGetStereoProjectionMatrix = 12;  // byte offset 0x60
inline constexpr std::size_t kMinVtableSlots = 24;
inline constexpr std::size_t kMaxVtableSlots = 128;

// FFakeStereoRenderingDevice: FOV (horizontal degrees), width, height as floats.
inline constexpr std::size_t kFakeDeviceFovOffset = 0x10;

// First bytes of the original slot functions in this build.
inline constexpr std::uint8_t kSlot11Prologue[] = {0x48, 0x8B, 0xC4, 0x48, 0x89, 0x68, 0x10, 0x48,
                                                   0x89, 0x70, 0x18, 0x57, 0x48, 0x83, 0xEC, 0x70};
inline constexpr std::uint8_t kSlot12Prologue[] = {0x48, 0x89, 0x5C, 0x24, 0x08, 0x57, 0x48, 0x83,
                                                   0xEC, 0x20, 0xF3, 0x0F, 0x10, 0x41, 0x10};

}  // namespace alters::facts
