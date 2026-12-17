#!/usr/bin/env bash
set -euo pipefail

repo=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
cd "$repo"

debug=false
install_exe=false
dry_run=false
fetch_sdk=false
build_target=uevr

while (($#)); do
  case "$1" in
    --debug) debug=true; shift ;;
    --install) install_exe=true; shift ;;
    --dry-run) dry_run=true; shift ;;
    --fetch-sdk) fetch_sdk=true; shift ;;
    --ds2) build_target=ds2; shift ;;
    --sm2) build_target=sm2; shift ;;
    --007) build_target=007; shift ;;
    --ac7) build_target=ac7; shift ;;
    --control) build_target=control; shift ;;
    --aw2) build_target=aw2; shift ;;
    --alters) build_target=alters; shift ;;
    --mafia) build_target=mafia; shift ;;
    --target)
      if (($# < 2)); then
        printf '%s\n' '--target requires a value (uevr, ds2, sm2, 007, ac7, control, aw2, or alters)' >&2
        exit 2
      fi
      build_target="$2"
      shift 2
      ;;
    --target=*)
      build_target="${1#--target=}"
      shift
      ;;
    *)
      printf 'unknown option: %s\n' "$1" >&2
      exit 2
      ;;
  esac
done

case "$build_target" in
  uevr|ds2|sm2|007|ac7|control|aw2|alters|mafia) ;;
  *)
    printf 'unknown --target: %s (expected uevr, ds2, sm2, 007, ac7, control, aw2, or alters)\n' "$build_target" >&2
    exit 2
    ;;
esac

if [[ "$dry_run" == true && "$fetch_sdk" == true ]]; then
  printf '%s\n' '--dry-run cannot be combined with --fetch-sdk' >&2
  exit 2
fi

XWIN=${FLAT3D_XWIN_DIR:-$HOME/.local/share/flat-to-3d/xwin}
CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$repo/target/win}
RUSTFLAGS="-Clinker=rust-lld -Ctarget-feature=+crt-static -Lnative=$XWIN/crt/lib/x86_64 -Lnative=$XWIN/sdk/lib/um/x86_64 -Lnative=$XWIN/sdk/lib/ucrt/x86_64"
target=x86_64-pc-windows-msvc
fix="run tools/build-win.sh --fetch-sdk, or \$HOME/.local/share/flat-to-3d/tools/xwin --accept-license splat --output \"\$XWIN\""

if [[ "$fetch_sdk" == true ]]; then
  "$HOME/.local/share/flat-to-3d/tools/xwin" --accept-license splat --output "$XWIN"
fi

check_xwin_libs() {
  if [[ ! -d "$XWIN/crt/lib/x86_64" || ! -d "$XWIN/sdk/lib/um/x86_64" || ! -d "$XWIN/sdk/lib/ucrt/x86_64" || \
        ! -f "$XWIN/crt/lib/x86_64/libcmt.lib" || ! -f "$XWIN/crt/lib/x86_64/libvcruntime.lib" || \
        ! -f "$XWIN/sdk/lib/um/x86_64/kernel32.lib" || ! -f "$XWIN/sdk/lib/ucrt/x86_64/libucrt.lib" ]]; then
    printf 'Windows MSVC SDK libraries are missing under %s; fix: %s\n' "$XWIN" "$fix" >&2
    exit 3
  fi
}

verify_pe_and_hash() {
  local artifact=$1
  local magic
  magic=$(od -An -N2 -tc "$artifact" | tr -d ' \n')
  if [[ "$magic" != MZ ]]; then
    printf 'built file does not have an MZ header: %s\n' "$artifact" >&2
    exit 1
  fi
  sha256sum "$artifact"
}

build_cmake_dll_target() {
  local src_subdir=$1
  local build_subdir=$2
  local dll_name=$3
  local dist_subdir=$4
  local install_rel=$5

  local cmake_cfg
  cmake_cfg=$([[ "$debug" == true ]] && printf Debug || printf Release)
  local cmake_build_dir="$CARGO_TARGET_DIR/$build_subdir"
  local source_dll="$cmake_build_dir/$dll_name"
  local dist_dir="$repo/dist/games/$dist_subdir"
  local dist_dll="$dist_dir/$dll_name"
  local install_dll_path="${XDG_DATA_HOME:-$HOME/.local/share}/flat3d/bin/$install_rel/$dll_name"
  local cmake_cfg_cmd=(
    cmake
    -S "$repo/games/$src_subdir"
    -B "$cmake_build_dir"
    -G Ninja
    "-DCMAKE_TOOLCHAIN_FILE=$repo/cmake/clang-cl-xwin.cmake"
    "-DXWIN_DIR=$XWIN"
    "-DCMAKE_BUILD_TYPE=$cmake_cfg"
  )
  local cmake_build_cmd=(cmake --build "$cmake_build_dir" -j "${JOBS:-6}")

  if [[ "$dry_run" == true ]]; then
    printf 'XWIN=%s\n' "$XWIN"
    printf 'CMAKE_BUILD_DIR=%s\n' "$cmake_build_dir"
    printf '%q' "${cmake_cfg_cmd[0]}"
    printf ' %q' "${cmake_cfg_cmd[@]:1}"
    printf '\n'
    printf '%q' "${cmake_build_cmd[0]}"
    printf ' %q' "${cmake_build_cmd[@]:1}"
    printf '\n'
    printf 'mkdir -p %q && cp %q %q\n' "$dist_dir" "$source_dll" "$dist_dll"
    if [[ "$install_exe" == true ]]; then
      printf 'install -Dm755 %q %q\n' "$dist_dll" "$install_dll_path"
    fi
    exit 0
  fi

  check_xwin_libs
  if [[ ! -d "$XWIN/crt/include" ]]; then
    printf 'Windows MSVC CRT headers are missing under %s/crt/include; fix: %s\n' "$XWIN" "$fix" >&2
    exit 3
  fi
  for tool in cmake ninja clang-cl lld-link; do
    if ! command -v "$tool" >/dev/null 2>&1; then
      printf "required Windows C++ cross-build tool %s is missing; run inside \$FLAT3D_BUILD_BOX\n" "$tool" >&2
      exit 3
    fi
  done

  "${cmake_cfg_cmd[@]}"
  "${cmake_build_cmd[@]}"
  mkdir -p "$dist_dir"
  cp "$source_dll" "$dist_dll"
  verify_pe_and_hash "$dist_dll"
  if [[ "$install_exe" == true ]]; then
    install -Dm755 "$dist_dll" "$install_dll_path"
  fi
  exit 0
}

if [[ "$build_target" == sm2 ]]; then
  spidy_args=()
  [[ "$debug" == true ]] && spidy_args+=(--debug)
  [[ "$install_exe" == true ]] && spidy_args+=(--install)
  [[ "$dry_run" == true ]] && spidy_args+=(--dry-run)
  exec bash "$repo/tools/build-spidy.sh" "${spidy_args[@]}"
fi

if [[ "$build_target" == ds2 ]]; then
  build_cmake_dll_target "death-stranding-2" "ds2-cmake" "version.dll" "death-stranding-2" "decima"
fi

if [[ "$build_target" == 007 ]]; then
  build_cmake_dll_target "007-first-light" "007-cmake" "dinput8.dll" "007-first-light" "glacier"
fi

if [[ "$build_target" == ac7 ]]; then
  build_cmake_dll_target "ace-combat-7" "ac7-cmake" "version.dll" "ace-combat-7" "ac7-sbs"
fi

if [[ "$build_target" == control ]]; then
  build_cmake_dll_target "control" "control-cmake" "version.dll" "control" "control-sbs"
fi

if [[ "$build_target" == alters ]]; then
  build_cmake_dll_target "the-alters" "alters-cmake" "dxgi.dll" "the-alters" "alters"
fi

if [[ "$build_target" == mafia ]]; then
  build_cmake_dll_target "mafia-the-old-country" "mafia-cmake" "dxgi.dll" "mafia-the-old-country" "mafia"
fi

if [[ "$build_target" == aw2 ]]; then
  build=(cargo build --locked)
  [[ "$debug" == false ]] && build+=(--release)
  build+=(-p flat3d-aw2-proxy --target "$target")
  source_dll="$CARGO_TARGET_DIR/$target/$([[ "$debug" == true ]] && printf debug || printf release)/version.dll"
  dist_dir="$repo/dist/games/alan-wake-2"
  dist_dll="$dist_dir/version.dll"
  install_dll_path="${XDG_DATA_HOME:-$HOME/.local/share}/flat3d/bin/aw2/version.dll"

  if [[ "$dry_run" == true ]]; then
    printf 'XWIN=%s\n' "$XWIN"
    printf 'RUSTFLAGS=%s\n' "$RUSTFLAGS"
    printf 'CARGO_TARGET_DIR=%s\n' "$CARGO_TARGET_DIR"
    printf 'RUSTFLAGS=%q CARGO_TARGET_DIR=%q' "$RUSTFLAGS" "$CARGO_TARGET_DIR"
    printf ' %q' "${build[@]}"
    printf '\n'
    printf 'mkdir -p %q && cp %q %q\n' "$dist_dir" "$source_dll" "$dist_dll"
    if [[ "$install_exe" == true ]]; then
      printf 'install -Dm755 %q %q\n' "$dist_dll" "$install_dll_path"
    fi
    exit 0
  fi

  check_xwin_libs
  if ! rustup target list --installed | grep -Fxq "$target"; then
    printf 'Rust target %s is missing; fix: rustup target add %s\n' "$target" "$target" >&2
    exit 3
  fi

  RUSTFLAGS="$RUSTFLAGS" CARGO_TARGET_DIR="$CARGO_TARGET_DIR" "${build[@]}"
  mkdir -p "$dist_dir"
  cp "$source_dll" "$dist_dll"
  verify_pe_and_hash "$dist_dll"
  if [[ "$install_exe" == true ]]; then
    install -Dm755 "$dist_dll" "$install_dll_path"
  fi
  exit 0
fi

check_xwin_libs

if ! rustup target list --installed | grep -Fxq "$target"; then
  printf 'Rust target %s is missing; fix: rustup target add %s\n' "$target" "$target" >&2
  exit 3
fi

build=(cargo build --locked)
[[ "$debug" == false ]] && build+=(--release)
build+=(-p flat3d-uevr-inject --target "$target")
source_exe="$CARGO_TARGET_DIR/$target/$([[ "$debug" == true ]] && printf debug || printf release)/flat3d-uevr-inject.exe"
dist_exe="$repo/dist/tools/flat3d-uevr-inject.exe"
install_exe_path="${XDG_DATA_HOME:-$HOME/.local/share}/flat3d/bin/flat3d-uevr-inject.exe"

if [[ "$dry_run" == true ]]; then
  printf 'XWIN=%s\n' "$XWIN"
  printf 'RUSTFLAGS=%s\n' "$RUSTFLAGS"
  printf 'CARGO_TARGET_DIR=%s\n' "$CARGO_TARGET_DIR"
  printf 'RUSTFLAGS=%q CARGO_TARGET_DIR=%q' "$RUSTFLAGS" "$CARGO_TARGET_DIR"
  printf ' %q' "${build[@]}"
  printf '\n'
  printf 'mkdir -p %q && cp %q %q\n' "$repo/dist/tools" "$source_exe" "$dist_exe"
  if [[ "$install_exe" == true ]]; then
    printf 'install -Dm755 %q %q\n' "$dist_exe" "$install_exe_path"
  fi
  exit 0
fi

RUSTFLAGS="$RUSTFLAGS" CARGO_TARGET_DIR="$CARGO_TARGET_DIR" "${build[@]}"
mkdir -p "$repo/dist/tools"
cp "$source_exe" "$dist_exe"
verify_pe_and_hash "$dist_exe"

if [[ "$install_exe" == true ]]; then
  install -Dm755 "$dist_exe" "$install_exe_path"
fi
