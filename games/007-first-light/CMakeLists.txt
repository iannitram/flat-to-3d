cmake_minimum_required(VERSION 3.24)
project(flat3d_007_glacier_sbs VERSION 0.1.0 LANGUAGES CXX)

# 007 First Light (`steam:3768760`, IO Interactive Glacier Engine, Direct3D 12)
# `Retail/dinput8.dll` stereo3d + 3840x1080 Full-SBS plugin (#291, #294, #295, #296, #298;
# SPEC M31, M40; rulings 7, 21, 44, 52, 56, 57, 64, 66, 67, 70, 74, 75, 77).
#
# Cross-compiled on Linux with clang-cl + lld-link against the xwin Windows SDK:
#   tools/build-win.sh --007 --install
#
# Provenance & License:
#   - Flat to 3D (`GPL-3.0-only`)
#   - Pattern-hook & `Retail/dinput8.dll` Glacier plugin architecture modeled on
#     `OrfeasZ/ZKntSDK` (GPL-3.0-or-later) and `OrfeasZ/ZHMModSDK` (GPL-3.0)
#   - Direct3D 12 `3840x1080` Full-SBS swapchain composition & `1920x1080` borderless
#     client-rect aspect spoofing derived from `AndrewGaspar/threshold` (MIT)

add_library(glacier_dinput8_proxy SHARED
    src/proxy_dinput8.cpp
    src/detour.cpp
    src/dummy_vr_probe.cpp
    src/live_control.cpp
    src/sbs_present.cpp
    dinput8.def
)

target_compile_features(glacier_dinput8_proxy PRIVATE cxx_std_20)

target_include_directories(glacier_dinput8_proxy PRIVATE
    "${CMAKE_CURRENT_SOURCE_DIR}/include"
)

target_compile_definitions(glacier_dinput8_proxy PRIVATE
    WIN32_LEAN_AND_MEAN
    NOMINMAX
    UNICODE
    _UNICODE
    _CRT_SECURE_NO_WARNINGS
)

if(MSVC)
    target_compile_options(glacier_dinput8_proxy PRIVATE /W4 /EHsc /permissive-)
endif()

# Links strictly Windows SDK system libraries (ruling 70: zero external VR runtime dependencies).
target_link_libraries(glacier_dinput8_proxy PRIVATE
    d3d12
    dxgi
    ws2_32
    user32
    kernel32
)

set_target_properties(glacier_dinput8_proxy PROPERTIES
    OUTPUT_NAME "dinput8"
    PREFIX ""
    SUFFIX ".dll"
)
