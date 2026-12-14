// SPDX-License-Identifier: GPL-3.0-only AND MIT
// Flat to 3D — Control (`steam:870780`, Remedy Northlight) verified binary/DLL constants from
// `docs/hooks/870780-control.md` (`GR` `#287`) and `third_party/threshold-sbs/` (#451).
//
// MIT License attribution for `threshold` constants (`app_rmdwin10_f.dll` `0x67e06a82`, etc.):
//   Copyright (c) 2026 Andrew Gaspar (`third_party/threshold-sbs/LICENSE`).

#pragma once

#include <cstdint>

#include "controlsbs/threshold_math.hpp"

namespace controlsbs {

// Verified Steam install & PE header facts (`docs/hooks/870780-control.md`, GR #287).
inline constexpr std::uint32_t kSteamAppId = 870780;
inline constexpr std::uint32_t kSteamBuildId = 21225456;
inline constexpr const char* kNorthlightFileVersion = "0.0.518.2177";

// DX11 baseline facts (`GR` #287 Header + shaders section, for cross-track audit parity).
inline constexpr const char* kControlDx11ExeSha256 =
    "0b0d1023d13ccf532d58374f320ea67ee9517465e7015cf4e5e29156afd03160";
inline constexpr const char* kD3dRmdWin7DllSha256 =
    "8811716b71ec719c666142a371f8205bb20fc42f2349e4f076437824053ced90";
inline constexpr int kLostiFix101TotalHashes = 41;
inline constexpr int kLostiFix101MatchedHashes = 6;
inline constexpr int kLostiFix101MissingHashes = 35;

// DX12 runtime module names (`GR` #287 row H10: `d3d_rmdwin10_f.dll` imports `d3d12.dll` and
// `dxgi.dll` `CreateDXGIFactory1`; `Control_DX12.exe` is the active DX12 host executable).
inline constexpr const wchar_t* kTargetExeName = L"Control_DX12.exe";
inline constexpr const wchar_t* kD3dWin10DllName = L"d3d_rmdwin10_f.dll";
inline constexpr const wchar_t* kRendererWin10DllName = L"renderer_rmdwin10_f.dll";
inline constexpr const wchar_t* kAppWin10DllName = L"app_rmdwin10_f.dll";
inline constexpr const wchar_t* kCoherentUiDllName = L"CoherentUIGT.dll";

// Analysed March 2025 (`2025-03-23`) PE TimeDateStamp for `app_rmdwin10_f.dll` from
// `third_party/threshold-sbs/window.cpp` (`kAppStamp = 0x67e06a82`).
inline constexpr std::uint32_t kAppWin10AnalyzedStamp = 0x67e06a82u;

// Configuration and frame-telemetry filenames beside `Control_DX12.exe`.
inline constexpr const wchar_t* kConfigFileName = L"flat3d-control.ini";
inline constexpr const wchar_t* kLogFileName = L"flat3d-control-threshold.log";

}  // namespace controlsbs
