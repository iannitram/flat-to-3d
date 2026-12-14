cmake_minimum_required(VERSION 3.24)
project(flat3d_ac7_sbs_proxy VERSION 0.1.0 LANGUAGES CXX)

# ACE COMBAT 7: SKIES UNKNOWN (`steam:502500`, Unreal Engine 4.18, Direct3D 11)
# Clean-room GPL-3.0 `version.dll` proxy & `UEngine::StereoRenderingDevice` (`GEngine + 0xAC8`)
# Full-SBS stereo plugin (#41, #47, SPEC M20, rulings 21, 52, 64, 67, 70).
#
# Cross-compiled on Linux with clang-cl + lld-link against the xwin Windows SDK:
#   tools/build-win.sh --ac7 --install

add_library(ac7_version_proxy SHARED
    src/proxy_version.cpp
    src/stereo_device.cpp
    version.def
)

target_compile_features(ac7_version_proxy PRIVATE cxx_std_20)

target_include_directories(ac7_version_proxy PRIVATE
    "${CMAKE_CURRENT_SOURCE_DIR}/include"
)

target_compile_definitions(ac7_version_proxy PRIVATE
    WIN32_LEAN_AND_MEAN
    NOMINMAX
    UNICODE
    _UNICODE
    _CRT_SECURE_NO_WARNINGS
)

if(MSVC)
    target_compile_options(ac7_version_proxy PRIVATE /W4 /EHsc /permissive-)
endif()

target_link_libraries(ac7_version_proxy PRIVATE
    kernel32
    user32
)

set_target_properties(ac7_version_proxy PROPERTIES
    OUTPUT_NAME "version"
    PREFIX ""
    SUFFIX ".dll"
)
