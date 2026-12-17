// SPDX-License-Identifier: GPL-3.0-only
// Flat to 3D — The Alters (`steam:1601570`) D3D12 backbuffer UI dual-viewport pass (#490).
#pragma once

namespace alters {

using LogFn = void (*)(const char* fmt, ...);

void InitUiSbs(LogFn log_fn, bool enabled);
void SetStereoActive(bool active);
void OnFactoryCreated(void* factory);

}  // namespace alters
