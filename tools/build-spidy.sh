#!/usr/bin/env bash
# Cross-compile Marvel's Spider-Man 2 Full-SBS proxy DLL (games/spiderman2 -> version.dll)
# on Linux using clang-cl + lld-link + xwin inside the build container ($FLAT3D_BUILD_BOX).
# Performs zero network fetches and verifies zero VR runtime imports in the built PE binary.
#
# Usage:
#   tools/build-spidy.sh [--dry-run] [--debug] [--install] [--build-dir <dir>] [build-dir]
#   tools/build-spidy.sh --verify-pe <path/to/version.dll>
set -euo pipefail

usage() {
  cat <<'EOF'
usage: tools/build-spidy.sh [--dry-run] [--debug] [--install] [--build-dir <dir>] [--verify-pe <dll>]
EOF
}

here="$(cd "$(dirname "$0")/.." && pwd)"
src="$here/games/spiderman2"
toolchain="$here/cmake/clang-cl-xwin.cmake"
default_build="${XDG_CACHE_HOME:-$HOME/.cache}/flat-to-3d/build-sm2vr-sbs"
build_dir=""
build_type="Release"
dry_run=0
do_install=0
verify_target=""

while (($#)); do
  case "$1" in
    --dry-run)
      dry_run=1
      shift
      ;;
    --debug)
      build_type="Debug"
      shift
      ;;
    --install)
      do_install=1
      shift
      ;;
    --build-dir)
      (($# >= 2)) || { usage >&2; exit 2; }
      build_dir="$2"
      shift 2
      ;;
    --verify-pe)
      (($# >= 2)) || { usage >&2; exit 2; }
      verify_target="$2"
      shift 2
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    -*)
      usage >&2
      exit 2
      ;;
    *)
      if [[ -z "$build_dir" ]]; then
        build_dir="$1"
        shift
      else
        usage >&2
        exit 2
      fi
      ;;
  esac
done

verify_pe() {
  local dll_path="$1"
  python3 - "$dll_path" <<'PY'
import pathlib
import re
import struct
import sys

FORBIDDEN_RE = re.compile(r"(?:open[xv]r|^xr[A-Z][A-Za-z0-9_]*)", re.ASCII)


def read_cstr(blob: bytes, off: int) -> str:
    if off < 0 or off >= len(blob):
        raise ValueError(f"out-of-bounds RVA string offset {off}")
    end = blob.find(b"\x00", off)
    if end == -1:
        raise ValueError(f"unterminated ASCII string at offset {off}")
    return blob[off:end].decode("ascii", errors="replace")


def verify(path: pathlib.Path) -> tuple[list[str], list[str]]:
    data = path.read_bytes()
    if len(data) < 0x100 or data[:2] != b"MZ":
        raise ValueError("missing MZ DOS header")
    (pe_off,) = struct.unpack_from("<I", data, 0x3C)
    if pe_off + 24 > len(data) or data[pe_off : pe_off + 4] != b"PE\x00\x00":
        raise ValueError("missing PE\\0\\0 signature")

    machine, num_sections, _, _, _, opt_size, _ = struct.unpack_from(
        "<HHIIIHH", data, pe_off + 4
    )
    if machine != 0x8664:
        raise ValueError(f"expected x86_64 PE machine 0x8664, got 0x{machine:04x}")

    opt_off = pe_off + 24
    if opt_off + opt_size > len(data) or opt_size < 112:
        raise ValueError("truncated PE32+ optional header")
    (magic,) = struct.unpack_from("<H", data, opt_off)
    if magic != 0x20B:
        raise ValueError(f"expected PE32+ magic 0x20b, got 0x{magic:04x}")

    (num_rva_sizes,) = struct.unpack_from("<I", data, opt_off + 108)
    dd_off = opt_off + 112
    sec_off = opt_off + opt_size
    sections = []
    for idx in range(num_sections):
        base = sec_off + idx * 40
        if base + 40 > len(data):
            raise ValueError("truncated section header table")
        name, vsize, vaddr, raw_size, raw_ptr = struct.unpack_from(
            "<8sIIII", data, base
        )
        span = max(vsize, raw_size)
        sections.append((vaddr, span, raw_ptr, raw_size, name.rstrip(b"\x00")))

    def rva_to_off(rva: int) -> int:
        for vaddr, span, raw_ptr, raw_size, _ in sections:
            if vaddr <= rva < vaddr + max(span, 1):
                delta = rva - vaddr
                if delta >= raw_size:
                    raise ValueError(f"RVA 0x{rva:x} lies in uninitialized virtual tail")
                return raw_ptr + delta
        raise ValueError(f"unmapped RVA 0x{rva:x}")

    dlls: list[str] = []
    symbols: list[str] = []

    def walk_thunks(thunk_rva: int) -> None:
        if thunk_rva == 0:
            return
        pos = rva_to_off(thunk_rva)
        while True:
            if pos + 8 > len(data):
                raise ValueError("truncated 64-bit import lookup table")
            (entry,) = struct.unpack_from("<Q", data, pos)
            pos += 8
            if entry == 0:
                break
            if entry & (1 << 63):
                continue
            hint_name_off = rva_to_off(entry & 0x7FFFFFFF)
            sym = read_cstr(data, hint_name_off + 2)
            symbols.append(sym)

    # Standard Import Directory (index 1: 20-byte IMAGE_IMPORT_DESCRIPTOR entries)
    if num_rva_sizes > 1 and dd_off + 16 <= opt_off + opt_size:
        imp_rva, imp_size = struct.unpack_from("<II", data, dd_off + 8)
        if imp_rva and imp_size:
            pos = rva_to_off(imp_rva)
            while pos + 20 <= len(data):
                ilt_rva, _, _, name_rva, iat_rva = struct.unpack_from("<IIIII", data, pos)
                pos += 20
                if ilt_rva == 0 and name_rva == 0 and iat_rva == 0:
                    break
                dll_name = read_cstr(data, rva_to_off(name_rva))
                dlls.append(dll_name)
                walk_thunks(ilt_rva or iat_rva)

    # Delay-Load Import Directory (index 13: 32-byte ImgDelayDescr entries)
    if num_rva_sizes > 13 and dd_off + 14 * 8 <= opt_off + opt_size:
        dly_rva, dly_size = struct.unpack_from("<II", data, dd_off + 13 * 8)
        if dly_rva and dly_size:
            pos = rva_to_off(dly_rva)
            while pos + 32 <= len(data):
                attrs, name_rva, _, iat_rva, int_rva, _, _, _ = struct.unpack_from(
                    "<IIIIIIII", data, pos
                )
                pos += 32
                if name_rva == 0 and int_rva == 0:
                    break
                if attrs & 1:
                    dlls.append(read_cstr(data, rva_to_off(name_rva)))
                    walk_thunks(int_rva or iat_rva)

    bad = []
    for d in dlls:
        if FORBIDDEN_RE.search(d.lower()):
            bad.append(f"DLL:{d}")
    for s in symbols:
        if FORBIDDEN_RE.search(s) or FORBIDDEN_RE.search(s.lower()):
            bad.append(f"SYM:{s}")
    if bad:
        raise ValueError(
            "forbidden VR runtime imports detected in PE binary: " + ", ".join(bad)
        )
    return dlls, symbols


target = pathlib.Path(sys.argv[1])
if not target.is_file():
    print(f"verify-pe: file not found: {target}", file=sys.stderr)
    sys.exit(1)
try:
    imported_dlls, imported_syms = verify(target)
except ValueError as exc:
    print(f"verify-pe: {target}: {exc}", file=sys.stderr)
    sys.exit(1)
print(
    f"verify-pe: ok {target} (x86_64 PE32+, {len(imported_dlls)} DLLs, "
    f"{len(imported_syms)} named imports, 0 VR runtime imports)"
)
PY
}

if [[ -n "$verify_target" ]]; then
  verify_pe "$verify_target"
  exit 0
fi

build="${build_dir:-$default_build}"
built_dll="$build/version.dll"
data_dest="${XDG_DATA_HOME:-$HOME/.local/share}/flat3d/bin/sm2vr-sbs/version.dll"
dist_dest="$here/dist/games/spiderman2/version.dll"

if [[ ! -f "$src/CMakeLists.txt" ]]; then
  echo "build-spidy: missing source tree at $src" >&2
  exit 1
fi

if ((dry_run)); then
  printf 'cmake -S %q -B %q -G Ninja -DCMAKE_TOOLCHAIN_FILE=%q -DCMAKE_BUILD_TYPE=%q\n' \
    "$src" "$build" "$toolchain" "$build_type"
  printf 'cmake --build %q -j %q\n' "$build" "${JOBS:-6}"
  printf '%q --verify-pe %q\n' "$0" "$built_dll"
  if ((do_install)); then
    printf 'install -Dm644 %q %q\n' "$built_dll" "$data_dest"
    printf 'install -Dm644 %q %q\n' "$built_dll" "$dist_dest"
  fi
  exit 0
fi

cmake -S "$src" -B "$build" -G Ninja \
  -DCMAKE_TOOLCHAIN_FILE="$toolchain" \
  -DCMAKE_BUILD_TYPE="$build_type"
cmake --build "$build" -j "${JOBS:-6}"
verify_pe "$built_dll"

if ((do_install)); then
  install -Dm644 "$built_dll" "$data_dest"
  install -Dm644 "$built_dll" "$dist_dest"
  sha256sum "$data_dest" "$dist_dest"
fi
