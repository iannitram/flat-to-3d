# SPDX-License-Identifier: GPL-3.0-only
#
# Marvel's Spider-Man 2 (steam:2651280, v2.810.0.0) Full-SBS 3840x1080 DirectX 12 stereo proxy DLL.
# Forked from howesjamie5-code/SM2VR (f5f99d10, GPL-3.0) and IlyaMez/SpidyVR (GPL-3.0),
# layered with zero-RVA Halton(2,3) TAA / bloom gates from lecutis7of9/HEROVR v0.0.83 (5d0fc4f7, GPL-3.0)
# and 3840x1080 Full-SBS swapchain composition from AndrewGaspar/threshold (4eb9c5b0, MIT).
#
# Cross-compiles on Linux to Windows x64 version.dll via cmake/clang-cl-xwin.cmake with zero VR SDKs.

cmake_minimum_required(VERSION 3.24)
project(sm2vr_sbs VERSION 0.1.0 LANGUAGES C CXX)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_EXTENSIONS OFF)

set(SM2SBS_MINHOOK_DIR "$ENV{FLAT3D_MINHOOK_DIR}" CACHE PATH "Optional local MinHook checkout directory")

set(SM2SBS_SOURCES
    src/proxy_version.cpp
    src/detour.cpp
    src/live_control.cpp
    src/stereo_rig.cpp
    src/sbs_compositor.cpp
    version.def
)

if(SM2SBS_MINHOOK_DIR AND EXISTS "${SM2SBS_MINHOOK_DIR}/include/MinHook.h")
    message(STATUS "sm2vr_sbs: integrating local MinHook from ${SM2SBS_MINHOOK_DIR}")
    list(APPEND SM2SBS_SOURCES
        "${SM2SBS_MINHOOK_DIR}/src/buffer.c"
        "${SM2SBS_MINHOOK_DIR}/src/hook.c"
        "${SM2SBS_MINHOOK_DIR}/src/trampoline.c"
        "${SM2SBS_MINHOOK_DIR}/src/hde/hde64.c"
    )
endif()

add_library(sm2vr_sbs SHARED ${SM2SBS_SOURCES})

set_target_properties(sm2vr_sbs PROPERTIES
    OUTPUT_NAME "version"
    PREFIX ""
    SUFFIX ".dll"
)

target_include_directories(sm2vr_sbs PRIVATE
    "${CMAKE_CURRENT_SOURCE_DIR}/include"
)

if(SM2SBS_MINHOOK_DIR AND EXISTS "${SM2SBS_MINHOOK_DIR}/include/MinHook.h")
    target_include_directories(sm2vr_sbs PRIVATE
        "${SM2SBS_MINHOOK_DIR}/include"
        "${SM2SBS_MINHOOK_DIR}/src"
    )
    target_compile_definitions(sm2vr_sbs PRIVATE SM2SBS_WITH_MINHOOK=1)
endif()

target_compile_definitions(sm2vr_sbs PRIVATE
    WIN32_LEAN_AND_MEAN
    NOMINMAX
    UNICODE
    _UNICODE
    _CRT_SECURE_NO_WARNINGS
)

if(MSVC)
    target_compile_options(sm2vr_sbs PRIVATE /W4 /EHsc /permissive-)
endif()

# Link strictly Windows SDK system import libraries (zero VR runtime loaders).
target_link_libraries(sm2vr_sbs PRIVATE
    d3d12
    dxgi
    d3dcompiler
    user32
    kernel32
)

find_package(Python3 COMPONENTS Interpreter QUIET)
if(Python3_Interpreter_FOUND)
    add_custom_command(TARGET sm2vr_sbs POST_BUILD
        COMMAND "${CMAKE_CURRENT_SOURCE_DIR}/../../tools/build-spidy.sh" --verify-pe "$<TARGET_FILE:sm2vr_sbs>"
        COMMENT "Verifying version.dll PE import table has zero VR runtime imports"
        VERBATIM
    )
endif()
