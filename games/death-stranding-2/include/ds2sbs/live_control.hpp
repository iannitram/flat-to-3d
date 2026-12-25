// SPDX-License-Identifier: GPL-3.0-only
// Flat to 3D — Death Stranding 2 (`steam:3280350`) `flat3d-live 1` live control poller and async
// atomic `VK_F8` write-back (`#553`, SPEC M41, rulings 79 & 80).

#pragma once

namespace ds2sbs::live {

/// Reads `FLAT3D_LIVE_CONTROL` (falling back to Wine `Z:` XDG/HOME `<data>/live/steam-3280350.txt`)
/// and `FLAT3D_LIVE_DEPTH` after `flat3d-decima.ini` has loaded `base_ipd_mm`.
void InitFromEnvironment(float base_ipd_mm) noexcept;

/// Polls the `flat3d-live 1` record at most once every 500 ms (zero heap allocation) and updates
/// `GlobalRig()` depth and `StereoSbs` / `FlatCenter` mode when `seq` advances.
void Poll() noexcept;

/// Publishes an in-game `VK_F8` `3D <-> 2D` toggle back to `flat3d-live 1` (`seq + 1`, atomic
/// `.tmp` + `MoveFileExW` on a background thread-pool work item).
void OnHotkeyStereoToggle(bool stereo_3d) noexcept;

}  // namespace ds2sbs::live
