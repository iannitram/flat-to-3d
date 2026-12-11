// Imported into flat-to-3d (GPL-3.0-only).
// Source: https://github.com/AndrewGaspar/threshold @ 4eb9c5b022dad251869c64a4b90aef1ba4e1ebac
// Upstream path: src/features/stereo/stereo.h
// License: MIT
// Credit: Andrew Gaspar

#pragma once

namespace th {

// Stereoscopic 3D: both eyes rendered from the same game update and composed side by side
// (docs/stereo.md). The game thread describes a frame once; on the renderer thread the main view's
// world render (RendererX86 vtable slot 15) runs once per eye inside the same engine frame, the HUD
// is drawn into each half, and the engine presents once.
void stereo_register();
void stereo_start();

}  // namespace th
