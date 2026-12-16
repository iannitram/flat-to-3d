// SPDX-License-Identifier: GPL-3.0-only
// Flat to 3D — The Alters (`steam:1601570`) proxy runtime shared between the dxgi.dll forwarder
// and the stereo device patch (#490).

#pragma once

namespace alters {

struct Config {
    double ipd_mm = 64.0;
    double convergence_m = 3.0;
    bool enabled = true;
    bool fov_from_game = true;
    bool swap_eyes = false;
};

// Appends one line to flat3d-alters.log beside the game exe. Thread-safe; silent outside the
// game process.
void Log(const char* fmt, ...);

// Reads flat3d-alters.ini beside the game exe (defaults when absent) and logs the values.
Config LoadConfig();

// Runs on the worker thread started from DllMain: waits for the engine's stereo device, checks
// the build, and installs the patched vtable. Never returns while the game runs (hotkeys).
void RunStereoWorker(const Config& config);

}  // namespace alters
