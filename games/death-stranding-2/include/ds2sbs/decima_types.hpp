// SPDX-License-Identifier: GPL-3.0-only
// Flat to 3D — Death Stranding 2 (`steam:3280350`) Decima RTTI & camera struct layouts (#444, #445).
//
// Field byte offsets and enum values derived from license-verified GPL-3.0 peer references:
// - ShadelessFox/odradek (`third_party/ds2-decima/odradek_ds2_camera_types.json`, GPL-3.0)
// - cauldronloader/cauldron (`third_party/ds2-decima/decima_rtti_sys.rs`, GPL-3.0)
// - ahvonenj/ds2-arachnophobia-mod (`third_party/ds2-decima/ds2_camera_hooks.cpp`, GPL-3.0)

#pragma once

#include <cstddef>
#include <cstdint>
#include <type_traits>

namespace ds2sbs::decima {

// ---------------------------------------------------------------------------
// Core math & transform primitives (`odradek_ds2_camera_types.json`)
// ---------------------------------------------------------------------------

struct Vec3 {
    float x;
    float y;
    float z;
    float w;
};
static_assert(offsetof(Vec3, x) == 0);
static_assert(offsetof(Vec3, y) == 4);
static_assert(offsetof(Vec3, z) == 8);
static_assert(offsetof(Vec3, w) == 12);
static_assert(sizeof(Vec3) == 16);

struct Vec3Pack {
    float x;
    float y;
    float z;
};
static_assert(sizeof(Vec3Pack) == 12);

struct Vec4 {
    float x;
    float y;
    float z;
    float w;
};
static_assert(offsetof(Vec4, x) == 0);
static_assert(offsetof(Vec4, y) == 4);
static_assert(offsetof(Vec4, z) == 8);
static_assert(offsetof(Vec4, w) == 12);
static_assert(sizeof(Vec4) == 16);

struct RotMatrix {
    Vec3Pack col0;  // +0x00: camera right basis vector
    Vec3Pack col1;  // +0x0c: camera up basis vector
    Vec3Pack col2;  // +0x18: camera forward basis vector
};
static_assert(offsetof(RotMatrix, col0) == 0);
static_assert(offsetof(RotMatrix, col1) == 12);
static_assert(offsetof(RotMatrix, col2) == 24);
static_assert(sizeof(RotMatrix) == 36);

struct WorldPosition {
    double x;
    double y;
    double z;
};
static_assert(sizeof(WorldPosition) == 24);

struct WorldTransform {
    WorldPosition position;  // +0x00 (24 B)
    RotMatrix orientation;   // +0x18 (36 B + 4 B trailing 8-byte alignment = 64 B)
};
static_assert(offsetof(WorldTransform, position) == 0);
static_assert(offsetof(WorldTransform, orientation) == 24);
static_assert(sizeof(WorldTransform) == 64);

struct Mat34 {
    Vec4 row0;  // +0x00
    Vec4 row1;  // +0x10
    Vec4 row2;  // +0x20
};
static_assert(offsetof(Mat34, row0) == 0);
static_assert(offsetof(Mat34, row1) == 16);
static_assert(offsetof(Mat34, row2) == 32);
static_assert(sizeof(Mat34) == 48);

struct Mat44 {
    union {
        struct {
            Vec4 col0;  // +0x00
            Vec4 col1;  // +0x10
            Vec4 col2;  // +0x20 (`m[2][0]` = horizontal asymmetric frustum shear)
            Vec4 col3;  // +0x30
        };
        float m[4][4];
    };
};
static_assert(offsetof(Mat44, col0) == 0);
static_assert(offsetof(Mat44, col1) == 16);
static_assert(offsetof(Mat44, col2) == 32);
static_assert(offsetof(Mat44, col3) == 48);
static_assert(sizeof(Mat44) == 64);

struct Frustum {
    Vec4 plane0;                 // +0x00
    Vec4 plane1;                 // +0x10
    Vec4 plane2;                 // +0x20
    Vec4 plane3;                 // +0x30
    Vec4 plane4;                 // +0x40
    Vec4 plane5;                 // +0x50
    std::int32_t plane_count;    // +0x60
    std::uint8_t pad_64[0x0c];   // +0x64..+0x70 (16-byte alignment before WorldTransform)
};
static_assert(offsetof(Frustum, plane0) == 0);
static_assert(offsetof(Frustum, plane1) == 16);
static_assert(offsetof(Frustum, plane2) == 32);
static_assert(offsetof(Frustum, plane3) == 48);
static_assert(offsetof(Frustum, plane4) == 64);
static_assert(offsetof(Frustum, plane5) == 80);
static_assert(offsetof(Frustum, plane_count) == 96);
static_assert(sizeof(Frustum) == 112);

// ---------------------------------------------------------------------------
// Decima camera, projection, and AA enums (`odradek_ds2_camera_types.json`)
// ---------------------------------------------------------------------------

enum class EProjectionMode : std::int32_t {
    Perspective = 0,
    Orthogonal = 1,
};

enum class EAAMode : std::int32_t {
    Default = -1,
    None = 0,
    FXAA = 1,
    SMAA_1X = 2,
    CustomJitter = 3,
    TAA = 4,
    PICO = 5,
    INTEL_TAA = 6,
    NX_UPSCALER = 7,
    NX_UPSCALER_NATIVE = 8,
};

enum class EDSCameraType : std::uint8_t {
    PhotoMode = 0,
    Subspace = 1,
    AutoDriveCutIn = 2,
    CutIn = 3,
    Ghost = 4,
    Dollman = 5,
    Subjective = 6,
    PrivateRoom = 7,
    Tps = 8,
    Zipline = 9,
    HiggsBurntEvent = 10,
    Showdown = 11,
    Around = 12,
    Undefined = 255,
};

// ---------------------------------------------------------------------------
// `ViewFrustumInfo` (size `0x60` = 96 B) & `CameraState`
// ---------------------------------------------------------------------------

struct ViewFrustumInfo {
    WorldTransform world_transform;   // +0x00 (64 B)
    float near_plane;                 // +0x40 (64)
    float far_plane;                  // +0x44 (68)
    float top;                        // +0x48 (72)
    float bottom;                     // +0x4c (76)
    float left;                       // +0x50 (80)
    float right;                      // +0x54 (84)
    EProjectionMode projection_mode;  // +0x58 (88)
    std::uint32_t pad_5c;             // +0x5c (92..96)
};
static_assert(std::is_standard_layout_v<ViewFrustumInfo>);
static_assert(offsetof(ViewFrustumInfo, world_transform) == 0x00);
static_assert(offsetof(ViewFrustumInfo, near_plane) == 0x40);
static_assert(offsetof(ViewFrustumInfo, far_plane) == 0x44);
static_assert(offsetof(ViewFrustumInfo, top) == 0x48);
static_assert(offsetof(ViewFrustumInfo, bottom) == 0x4c);
static_assert(offsetof(ViewFrustumInfo, left) == 0x50);
static_assert(offsetof(ViewFrustumInfo, right) == 0x54);
static_assert(offsetof(ViewFrustumInfo, projection_mode) == 0x58);
static_assert(sizeof(ViewFrustumInfo) == 0x60);

struct CameraState {
    ViewFrustumInfo frustum_info;       // +0x00 (`ViewFrustumInfo` base at +0)
    Frustum base_frustum;               // +0x60 (96)
    WorldTransform world_to_camera;     // +0xd0 (208)
    Mat44 camera_to_projected;          // +0x110 (272)
    Mat44 projected_to_camera;          // +0x150 (336)
    std::uint8_t reserved_190[0x10];    // +0x190..+0x1a0
    Mat44 world_to_projected;           // +0x1a0 (416)
};
static_assert(std::is_standard_layout_v<CameraState>);
static_assert(offsetof(CameraState, frustum_info) == 0x00);
static_assert(offsetof(CameraState, base_frustum) == 0x60);
static_assert(offsetof(CameraState, world_to_camera) == 0xd0);
static_assert(offsetof(CameraState, camera_to_projected) == 0x110);
static_assert(offsetof(CameraState, projected_to_camera) == 0x150);
static_assert(offsetof(CameraState, world_to_projected) == 0x1a0);
static_assert(sizeof(CameraState) == 0x1e0);

// ---------------------------------------------------------------------------
// `CameraEntity` & `DSCameraParameter` byte-offset constants
// (`odradek_ds2_camera_types.json` + `ds2_camera_hooks.cpp`)
// ---------------------------------------------------------------------------

namespace offsets {

// ViewFrustumInfo
inline constexpr std::size_t kViewFrustumWorldTransform = 0x00;  // 0
inline constexpr std::size_t kViewFrustumNear = 0x40;            // 64
inline constexpr std::size_t kViewFrustumFar = 0x44;             // 68
inline constexpr std::size_t kViewFrustumTop = 0x48;             // 72
inline constexpr std::size_t kViewFrustumBottom = 0x4c;          // 76
inline constexpr std::size_t kViewFrustumLeft = 0x50;            // 80
inline constexpr std::size_t kViewFrustumRight = 0x54;           // 84
inline constexpr std::size_t kViewFrustumProjectionMode = 0x58;  // 88

// CameraState
inline constexpr std::size_t kCameraStateBaseFrustum = 0x60;         // 96
inline constexpr std::size_t kCameraStateWorldToCamera = 0xd0;       // 208
inline constexpr std::size_t kCameraStateCameraToProjected = 0x110;  // 272
inline constexpr std::size_t kCameraStateProjectedToCamera = 0x150;  // 336
inline constexpr std::size_t kCameraStateWorldToProjected = 0x1a0;   // 416

// CameraEntity
inline constexpr std::size_t kCameraEntityOrientation = 0xe8;  // 232 (Entity::Orientation)
inline constexpr std::size_t kCameraEntityFov = 0x3d4;         // 980
inline constexpr std::size_t kCameraEntityNearFuzzy = 0x3f8;   // 1016
inline constexpr std::size_t kCameraEntityNearPlane = 0x43c;   // 1084
inline constexpr std::size_t kCameraEntityFarPlane = 0x440;    // 1088

// CameraParmFloat / CameraParmVec3 value field
inline constexpr std::size_t kCameraParmVal = 0x10;  // 16 (`CameraParmFloat.Val`, `CameraParmVec3.Val`)

// DSCameraParameter
inline constexpr std::size_t kDSCameraParamBase = 0x20;               // 32
inline constexpr std::size_t kDSCameraParamType = 0x28;               // 40 (`EDSCameraType`)
inline constexpr std::size_t kDSCameraParamBaseOffset = 0x30;         // 48 (`CameraParmVec3`)
inline constexpr std::size_t kDSCameraParamDistance = 0x98;           // 152 (`CameraParmFloat`)
inline constexpr std::size_t kDSCameraParamOffset = 0xd0;             // 208 (`CameraParmVec3`)
inline constexpr std::size_t kDSCameraParamFov = 0xf0;                // 240 (`CameraParmFloat`)
inline constexpr std::size_t kDSCameraParamCenterShift = 0x130;       // 304 (`CameraParmVec2`)
inline constexpr std::size_t kDSCameraParamDistAtRotXMin = 0x1a0;     // 416 (`CameraParmFloat`)
inline constexpr std::size_t kDSCameraParamDistAtRotXMax = 0x1b8;     // 440 (`CameraParmFloat`)
inline constexpr std::size_t kDSCameraParamNearPlane = 0x4d0;         // 1232 (`CameraParmFloat`)
inline constexpr std::uint32_t kDSCameraParamMinExpectedSize = 464;

// StreamingManager -> IStreamingSystem* (`ds2_camera_hooks.cpp`)
inline constexpr std::size_t kStreamingSystemOffset = 0x578;

}  // namespace offsets

// ---------------------------------------------------------------------------
// Minimal Decima RTTI & `IStreamingSystem` ABI definitions
// (`third_party/ds2-decima/decima_rtti_sys.rs` + `ds2_camera_hooks.cpp`)
// ---------------------------------------------------------------------------

enum class DecimaRTTIKind : std::uint8_t {
    Atom = 0,
    Pointer = 1,
    Container = 2,
    Enum = 3,
    Compound = 4,
    FlagsEnum = 5,
    Pod = 6,
    BitSetEnum = 7,
};

#pragma pack(push, 1)
struct DecimaRTTI {
    std::uint32_t id;
    DecimaRTTIKind kind;
    std::uint8_t flags;
};
#pragma pack(pop)
static_assert(sizeof(DecimaRTTI) == 6);

struct DecimaRTTICompound {
    DecimaRTTI rtti_base;                       // +0x00 (6 B)
    std::uint8_t bases_length;                  // +0x06
    std::uint8_t attributes_length;             // +0x07
    std::uint8_t message_handlers_length;       // +0x08
    std::uint8_t message_order_entries_length;  // +0x09
    std::uint8_t pad0;                          // +0x0a
    std::uint8_t pad1;                          // +0x0b (align u16/u32)
    std::uint16_t version;                      // +0x0c
    std::uint16_t pad_0e;                       // +0x0e
    std::uint32_t size;                         // +0x10
    std::uint16_t compound_flags;               // +0x14
    std::uint16_t pad_16;                       // +0x16
    void* func_constructor;                     // +0x18
    void* func_destructor;                      // +0x20
    void* func_from_string;                     // +0x28
    void* func_unk0;                            // +0x30
    void* func_to_string;                       // +0x38
    const char* type_name;                      // +0x40
};
static_assert(offsetof(DecimaRTTICompound, size) == 0x10);
static_assert(offsetof(DecimaRTTICompound, type_name) == 0x40);

struct GGUUID {
    std::uint8_t bytes[16];
};
static_assert(sizeof(GGUUID) == 16);

struct RTTIObjectVTable {
    const DecimaRTTI* (*get_rtti)(const void* self);
    void (*destructor)(void* self);
};

struct RTTIRefObject {
    const RTTIObjectVTable* vftable;  // +0x00
    GGUUID object_uuid;               // +0x08
    std::uint32_t ref_count;          // +0x18
    std::uint32_t pad_1c;             // +0x1c
};
static_assert(sizeof(RTTIRefObject) == 0x20);

template <typename T>
struct DecimaRef {
    T* ptr;
};

template <typename T>
struct DecimaArray {
    std::uint32_t count;
    std::uint32_t capacity;
    T* items;
};

struct IStreamingSystemEvents {
    virtual ~IStreamingSystemEvents() = default;
    virtual void OnFinishLoadGroup(const DecimaArray<DecimaRef<RTTIRefObject>>& objects) = 0;
    virtual void OnBeforeUnloadGroup(const DecimaArray<DecimaRef<RTTIRefObject>>& objects) = 0;
};

struct IStreamingSystemVTable {
    void* slot0_dtor;
    void* slot1;
    void* slot2;
    void (*add_event_listener)(void* self, IStreamingSystemEvents* listener);
};

}  // namespace ds2sbs::decima
