// SPDX-License-Identifier: GPL-3.0-only
// Flat to 3D — The Alters (`steam:1601570`, Unreal Engine 5, DX12) stereo math (#490).
//
// Pure math, no Windows headers, so tools/re/test_alters_stereo.py can build and run it on the
// host. Unreal conventions: FRotator is {Pitch, Yaw, Roll} in degrees, +X forward, +Y right,
// +Z up, distances in Unreal units (cm at WorldToMeters = 100). FMatrix is 16 doubles, row-major
// as Unreal stores it: m[row * 4 + col].

#pragma once

#include <cmath>

namespace alters::math {

struct Rotator {
    double pitch;
    double yaw;
    double roll;
};

struct Vec3 {
    double x;
    double y;
    double z;
};

inline constexpr double kPi = 3.14159265358979323846;
inline constexpr double kMinGameFovDeg = 20.0;
inline constexpr double kMaxGameFovDeg = 170.0;

// The camera's right axis (FRotationMatrix row 1, the image of +Y), built the way
// FRotationMatrix / FRotator::Quaternion build it from pitch, yaw and roll in degrees.
inline Vec3 RightAxis(const Rotator& r) noexcept {
    const double p = r.pitch * kPi / 180.0;
    const double y = r.yaw * kPi / 180.0;
    const double ro = r.roll * kPi / 180.0;
    const double sp = std::sin(p), cp = std::cos(p);
    const double sy = std::sin(y), cy = std::cos(y);
    const double sr = std::sin(ro), cr = std::cos(ro);
    return Vec3{sr * sp * cy - cr * sy, sr * sp * sy + cr * cy, -sr * cp};
}

// -1 for the left eye (even view index), +1 for the right eye (odd view index).
// `swap` exchanges the eyes. Only view indices 0 and 1 are stereo eyes; others return 0.
inline int EyeSign(int view_index, bool swap) noexcept {
    if (view_index != 0 && view_index != 1) return 0;
    const int sign = (view_index == 0) ? -1 : 1;
    return swap ? -sign : sign;
}

// World-space offset to add to the view location for one eye: R * (0, sign * ipd / 2, 0),
// with ipd in Unreal units (ipd_mm / 1000 * world_to_meters). Parallel cameras: the rotation
// is not changed.
inline Vec3 EyeOffset(const Rotator& rot, int eye_sign, double ipd_mm,
                      double world_to_meters) noexcept {
    const double half_uu = 0.5 * (ipd_mm / 1000.0) * world_to_meters * eye_sign;
    const Vec3 right = RightAxis(rot);
    return Vec3{right.x * half_uu, right.y * half_uu, right.z * half_uu};
}

inline bool IsUsableGameFov(double fov_deg) noexcept {
    return std::isfinite(fov_deg) && fov_deg >= kMinGameFovDeg && fov_deg <= kMaxGameFovDeg;
}

struct ProjectionEdit {
    double m00;
    double m11;
    double m20;
    bool fov_applied;
};

// Edits the matrix the original GetStereoProjectionMatrix wrote (reversed-Z, infinite far):
// (a) if `game_fov_deg` is usable, rebuild M00 = 1 / tan(fov / 2) and M11 = M00 * W / H,
//     where W / H is taken from the original as M11 / M00;
// (b) off-axis convergence: M[2][0] = sign * M00 * (ipd / 2) / convergence. With the left eye
//     shifted by -ipd/2 along +Y, a point straight ahead at the convergence distance then
//     projects to the centre of both eyes. Units cancel, so metres are used directly.
inline ProjectionEdit EditProjection(double* m, int eye_sign, double game_fov_deg,
                                     double ipd_mm, double convergence_m) noexcept {
    ProjectionEdit out{m[0], m[5], m[8], false};
    if (IsUsableGameFov(game_fov_deg) && m[0] != 0.0) {
        const double aspect_w_over_h = m[5] / m[0];
        const double m00 = 1.0 / std::tan(0.5 * game_fov_deg * kPi / 180.0);
        m[0] = m00;
        m[5] = m00 * aspect_w_over_h;
        out.fov_applied = true;
    }
    if (convergence_m > 0.0) {
        m[8] = eye_sign * m[0] * (0.5 * ipd_mm / 1000.0) / convergence_m;
    }
    out.m00 = m[0];
    out.m11 = m[5];
    out.m20 = m[8];
    return out;
}

}  // namespace alters::math
