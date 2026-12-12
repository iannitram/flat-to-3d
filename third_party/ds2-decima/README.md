# Death Stranding 2 / Decima Engine Reference Imports (`#444`, `#445`)

License-verified (`GPL-3.0`) Decima RTTI layouts, PE signature scanner, and `DS2.exe` v`1.10.89.0`
runtime camera/streaming hook references.

| File | Source repo & commit | License | Credit | Contents |
|---|---|---|---|---|
| `ds2_camera_hooks.cpp` | `ahvonenj/ds2-arachnophobia-mod` @ `edc1cf3e41cea4a4864d89af1d4cb5ab5a9b2ecd` (`src/main.cpp` lines `1-60`, `275-355`, `758-900`, `987-996`, `1060-1189`) | `GPL-3.0` | `ahvonenj` (building on `ShadelessFox/death-stranding-2-localizer`, `GPL-3.0`) | `DS2.exe` v`1.10.89.0` `DllMain` guard, `StreamingManager` signatures + `IStreamingSystem` (`+0x578`) event registration, vtable Detours helper, and `DSCameraParameter` RTTI discovery/modification (`pack`/`bankpatch` creature asset replacement omitted) |
| `check_patterns.py` | `ahvonenj/ds2-arachnophobia-mod` @ `edc1cf3e41cea4a4864d89af1d4cb5ab5a9b2ecd` (`tools/check_patterns.py`) | `GPL-3.0` | `ahvonenj` | Standalone Python PE `.text` section signature matcher for verifying `DS2.exe` patterns offline |
| `decima_rtti_sys.rs` | `cauldronloader/cauldron` @ `2cc6678ce79de009005738c2b66ec4e55d28d1e3` (`crates/libdecima_rtti/src/sys/mod.rs` + `crates/libdecima_core/src/types/core/rtti_object.rs`) | `GPL-3.0` | Pyrrha Wills and Cauldron contributors | Rust `#[repr(C)]` FFI definitions for `DecimaRTTI`, `DecimaRTTICompound`, `DecimaRTTICompoundAttribute`, `DecimaRTTIEnum`, and `RTTIObject` |
| `pe_pattern_scan.rs` | `cauldronloader/cauldron` @ `2cc6678ce79de009005738c2b66ec4e55d28d1e3` (`crates/cauldron/src/mem/offset.rs`) | `GPL-3.0` | Pyrrha Wills and Cauldron contributors | Rust IDA-style (`"48 89 05 ? ? ? ?"`) PE memory pattern scanner |
| `odradek_ds2_camera_types.json` | `ShadelessFox/odradek` @ `54d0fe2fbd0cbd1966bb89b7e48e48310069d2dd` (`odradek-game-ds2/src/main/resources/types.json`) | `GPL-3.0` | `ShadelessFox` | Extracted DS2 RTTI definitions for `ViewFrustumInfo`, `CameraState`, `CameraEntity`, `DSCameraParameter`, `CameraParmFloat`, `CameraParmVec3`, `WorldTransform`, `Mat44`, `Mat34`, `RotMatrix`, `Vec3`, `Vec4`, `Frustum`, `EAAMode`, `EProjectionMode`, and `EDSCameraType` |
