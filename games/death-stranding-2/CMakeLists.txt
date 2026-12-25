cmake_minimum_required(VERSION 3.24)
project(flat3d_ds2_decima_proxy VERSION 0.1.0 LANGUAGES CXX)

# Death Stranding 2 (`steam:3280350`, Decima Engine, Direct3D 12) `version.dll` stereo proxy
# (#445, SPEC M37, rulings 21, 44, 52, 64, 71).
#
# Cross-compiled on Linux with clang-cl + lld-link against the xwin Windows SDK:
#   cmake -S games/death-stranding-2 -B "$HOME/.cache/flat-to-3d/build-ds2" -G Ninja \
#     -DCMAKE_TOOLCHAIN_FILE="$PWD/cmake/clang-cl-xwin.cmake" \
#     -DCMAKE_BUILD_TYPE=Release
#   cmake --build "$HOME/.cache/flat-to-3d/build-ds2"

add_library(ds2_version_proxy SHARED
    src/proxy_version.cpp
    src/camera_hook.cpp
    src/code_patch.cpp
    src/live_control.cpp
    src/sbs_present.cpp
    src/two_views.cpp
    version.def
)

target_compile_features(ds2_version_proxy PRIVATE cxx_std_20)

target_include_directories(ds2_version_proxy PRIVATE
    "${CMAKE_CURRENT_SOURCE_DIR}/include"
)

target_compile_definitions(ds2_version_proxy PRIVATE
    WIN32_LEAN_AND_MEAN
    NOMINMAX
    UNICODE
    _UNICODE
    _CRT_SECURE_NO_WARNINGS
)

if(MSVC)
    target_compile_options(ds2_version_proxy PRIVATE /W4 /EHsc /permissive-)
endif()

target_link_libraries(ds2_version_proxy PRIVATE
    kernel32
    user32
    dxgi
    d3d12
)

set_target_properties(ds2_version_proxy PROPERTIES
    OUTPUT_NAME "version"
    PREFIX ""
    SUFFIX ".dll"
)
