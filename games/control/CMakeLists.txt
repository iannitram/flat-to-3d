# SPDX-License-Identifier: GPL-3.0-only AND MIT
#
# Control Ultimate Edition (`steam:870780`, Remedy Northlight Engine, Direct3D 12)
# Quiver-free `version.dll` Proton evaluation harness around `third_party/threshold-sbs/` (#451).
#
# Repository license: GPL-3.0-only (iannitram/flat-to-3d).
# Stereoscopic DX12 composition, borderless 3840x1080 -> 1920x1080 window aspect spoofing,
# +1920 px CoherentUIGT HUD draw replay, and per-eye temporal history isolation derived from
# `AndrewGaspar/threshold` @ `4eb9c5b022dad251869c64a4b90aef1ba4e1ebac`:
#   MIT License — Copyright (c) 2026 Andrew Gaspar (see `third_party/threshold-sbs/LICENSE`).
#
# Cross-compiled on Linux with clang-cl + lld-link against the xwin Windows SDK (ruling 21):
#   tools/build-win.sh --control --install

cmake_minimum_required(VERSION 3.24)
project(flat3d_control_threshold_proxy VERSION 0.1.0 LANGUAGES CXX)

add_library(control_version_proxy SHARED
    src/proxy_version.cpp
    src/window_spoof.cpp
    src/d3d12_sbs.cpp
    src/eyestate_mux.cpp
    version.def
)

target_compile_features(control_version_proxy PRIVATE cxx_std_20)

target_include_directories(control_version_proxy PRIVATE
    "${CMAKE_CURRENT_SOURCE_DIR}/include"
    "${CMAKE_CURRENT_SOURCE_DIR}/../../third_party/threshold-sbs"
)

target_compile_definitions(control_version_proxy PRIVATE
    WIN32_LEAN_AND_MEAN
    NOMINMAX
    UNICODE
    _UNICODE
    _CRT_SECURE_NO_WARNINGS
)

if(MSVC)
    target_compile_options(control_version_proxy PRIVATE /W4 /EHsc /permissive-)
endif()

# Link strictly standard Windows SDK import libraries (zero VR runtime dependencies, ruling 70).
target_link_libraries(control_version_proxy PRIVATE
    kernel32
    user32
    dxgi
    d3d12
)

set_target_properties(control_version_proxy PROPERTIES
    OUTPUT_NAME "version"
    PREFIX ""
    SUFFIX ".dll"
)
