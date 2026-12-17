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
    bool hud_sbs = true;
};

// Appends one line to flat3d-alters.log beside the game exe. Thread-safe; silent outside the
// game process.
void Log(const char* fmt, ...);

// Reads flat3d-alters.ini beside the game exe (defaults when absent) and logs the values.
Config LoadConfig();

// Called from DllMain only for a static load (before the exe's entry point): checks that the exe
// is the exact build and installs the GetProjectionData entry hook. Returns false and changes
// nothing on any mismatch.
bool InstallAtProcessStart();

// Runs on the worker thread started from DllMain: publishes the ini values to the hook and polls
// the hotkeys. It never touches the device. Never returns while the game runs.
void RunStereoWorker(const Config& config);

}  // namespace alters
