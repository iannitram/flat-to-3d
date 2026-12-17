cmake_minimum_required(VERSION 3.24)
project(flat3d_alters_dxgi_proxy VERSION 0.1.0 LANGUAGES CXX)

# The Alters (`steam:1601570`, Unreal Engine 5, Direct3D 12) `dxgi.dll` stereo proxy (#490).
#
# Cross-compiled on Linux with clang-cl + lld-link against the xwin Windows SDK:
#   tools/build-win.sh --alters

add_library(alters_dxgi_proxy SHARED
    src/proxy_dxgi.cpp
    src/stereo_device.cpp
    src/ui_sbs.cpp
    dxgi.def
)

target_compile_features(alters_dxgi_proxy PRIVATE cxx_std_20)

target_include_directories(alters_dxgi_proxy PRIVATE
    "${CMAKE_CURRENT_SOURCE_DIR}/include"
)

target_compile_definitions(alters_dxgi_proxy PRIVATE
    WIN32_LEAN_AND_MEAN
    NOMINMAX
    UNICODE
    _UNICODE
    _CRT_SECURE_NO_WARNINGS
)

if(MSVC)
    target_compile_options(alters_dxgi_proxy PRIVATE /W4 /EHsc /permissive-)
endif()

# No dxgi import: the proxy loads the real dxgi.dll from the system directory itself.
target_link_libraries(alters_dxgi_proxy PRIVATE
    kernel32
    user32
)

# Static CRT: the DLL then imports only kernel32 and user32, whatever runtime the prefix has.
set_target_properties(alters_dxgi_proxy PROPERTIES
    MSVC_RUNTIME_LIBRARY "MultiThreaded$<$<CONFIG:Debug>:Debug>"
    OUTPUT_NAME "dxgi"
    PREFIX ""
    SUFFIX ".dll"
)
