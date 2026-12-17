cmake_minimum_required(VERSION 3.24)
project(flat3d_mafia_probe VERSION 0.0.1 LANGUAGES CXX)

# Mafia: The Old Country (`steam:1941540`) probe `dxgi.dll` (#500). Not for release.
#   tools/build-win.sh --mafia

add_library(mafia_dxgi_probe SHARED src/probe_dxgi.cpp src/ui_sbs.cpp dxgi.def)
target_compile_features(mafia_dxgi_probe PRIVATE cxx_std_20)
target_compile_definitions(mafia_dxgi_probe PRIVATE WIN32_LEAN_AND_MEAN NOMINMAX UNICODE _UNICODE _CRT_SECURE_NO_WARNINGS)
if(MSVC)
    target_compile_options(mafia_dxgi_probe PRIVATE /W4 /EHsc /permissive-)
endif()
target_link_libraries(mafia_dxgi_probe PRIVATE kernel32)
set_target_properties(mafia_dxgi_probe PROPERTIES
    MSVC_RUNTIME_LIBRARY "MultiThreaded$<$<CONFIG:Debug>:Debug>"
    OUTPUT_NAME "dxgi"
    PREFIX ""
    SUFFIX ".dll"
)
