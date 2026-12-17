// SPDX-License-Identifier: GPL-3.0-only
// Flat to 3D — Mafia: The Old Country (`steam:1941540`) D3D12 backbuffer UI dual-viewport pass (#500).
#pragma once

namespace mafia {

using LogFn = void (*)(const char* fmt, ...);

void InitUiSbs(LogFn log_fn, bool enabled);
void SetStereoActive(bool active);
void OnFactoryCreated(void* factory);

}  // namespace mafia
