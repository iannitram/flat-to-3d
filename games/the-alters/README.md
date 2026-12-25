# The Alters (`steam:1601570`, Unreal Engine 5, DX12) — `dxgi.dll` stereo proxy (#490)

Full side-by-side stereo, 3840x1080 (1920x1080 per eye), for Xreal glasses. Two real views are
rendered in every frame; there is no alternate-eye rendering (ruling 78).

Launched with `-emulatestereo`, Unreal Engine 5 creates its built-in `FFakeStereoRenderingDevice`
and already draws two views per frame side by side. This first milestone replaces that device's
eye offset and projection with ours. Everything else (view rects, render targets, the swapchain)
stays the engine's own.

## What the proxy does

1. `DllMain` checks that the process is `TheAlters-Win64-Shipping.exe` (other processes only get
   forwarding) and clears `flat3d-alters.log`.
2. If the load is static (`DllMain`'s `lpReserved` is non-null: the exe imports `dxgi.dll`, so
   the proxy is loaded while the exe's imports are resolved, before the exe's entry point runs
   and before any engine thread exists), `DllMain` refuses any exe that is not this exact build:
   the PE header's TimeDateStamp, SizeOfImage and CheckSum must match, the GEngine RVA must lie in
   `.data`, and the `GetProjectionData` return RVA must follow a `call rbx` in `.text`. Only the
   exe's own headers and code bytes are read; no engine global.
3. Still in `DllMain`, at process start, it hooks the entry of `ULocalPlayer::GetProjectionData`
   (RVA `0x3a38480`). Its first 18 bytes must be
   `40 55 56 57 41 54 41 56 41 57 48 8D AC 24 18 F4 FF FF` (six pushes and
   `lea rbp, [rsp-0xbe8]`: no RIP-relative operand, no branch). They are copied to a trampoline
   followed by a 14-byte absolute jump (`FF 25 00000000` + address) back to RVA `0x3a38492`; the
   entry gets a 14-byte absolute jump to our hook plus four `int3` bytes, written under
   `VirtualProtect` and followed by `FlushInstructionCache` (all safe under the loader lock).
   No other thread of the game exists yet, so none can be executing the prologue while it is
   written. If the proxy is loaded late (a dynamic `LoadLibrary`, `lpReserved` null), it logs
   that the stereo takeover is off and only forwards.
   `DllMain` then starts a worker thread. The worker reads `flat3d-alters.ini`, enables the hook's
   takeover (the hook only forwards until then, and always with `enabled=0`), and afterwards only
   polls the hotkeys and logs; it never touches the device or its controller.
4. Our `GetProjectionData` runs on the game thread every frame, before slot 11, and the game
   thread is the one that creates and replaces the stereo device. When `GEngine + 0xfa8` holds a
   device we have not patched, the hook reads the `TSharedPtr` pair {object, controller}
   (`+0xfa8` / `+0xfb0`), checks that the vtable is `FFakeStereoRenderingDevice`'s (RVA
   `0x7fbd598`) and that slots 11 and 12 start with this build's bytes, adds one shared
   reference to the controller (compare-and-swap, only while the count is above zero; never
   released, so it leaks at exit), copies the vtable (every slot that points into `.text`, plus
   the qword in front), replaces slots 11 and 12 in the copy, and writes the copy's address into
   the object's first qword. Then it calls the original. The log names the thread that patched.
   If any check fails, it logs why and changes nothing: the game keeps running flat, or with the
   built-in stereo.
5. **Slot 11, `CalculateStereoViewOffset`:** for view 0 (left) and view 1 (right), the view
   location moves by `R · (0, ∓ipd/2, 0)`, with `R` built from the `FRotator` the way
   `FRotationMatrix` builds it and `ipd` in Unreal units (`ipd_mm / 1000 · WorldToMeters`).
   Parallel cameras: the rotation is not changed. Any other view index goes to the original.
   When called from `ULocalPlayer::GetProjectionData`, it records the game camera's FOV
   (`FMinimalViewInfo.FOV`, the float 0x18 bytes after the rotation) for that eye.
6. **Slot 12, `GetStereoProjectionMatrix`:** calls the original (reversed-Z, infinite far), then,
   if a usable game FOV (finite, 20 to 170 degrees) was recorded, rebuilds `M[0][0] = 1/tan(fov/2)`
   and `M[1][1] = M[0][0] · W/H` (W/H taken from the original as `M[1][1] / M[0][0]`), and sets the off-axis
   convergence term `M[2][0] = ∓M[0][0] · (ipd/2) / convergence` (left minus, right plus). The
   original ignores the view index; ours uses it.

The GEngine RVA (`0x9d26990`) and the `GetProjectionData` return RVA (`0x3a38905`) are fixed
addresses for one build of `TheAlters-Win64-Shipping.exe` (171,967,896 bytes, file version
5.5.4.0). The hook map with the unique byte patterns for every hook is
[`docs/hooks/1601570-the-alters.md`](../../docs/hooks/1601570-the-alters.md); scanning for them
instead of the build check is the remaining ruling 52 step.

## Why `dxgi.dll`

The exe imports two DLLs a proxy could stand in for: `WINMM.dll` and `dxgi.dll`.

- `dxgi.dll` has five exports that matter: `CreateDXGIFactory`, `CreateDXGIFactory1`,
  `CreateDXGIFactory2`, `DXGIDeclareAdapterRemovalSupport` and `DXGIGetDebugInterface1`. Those
  are all the exports of DXVK's `dxgi.dll` that Proton puts in the prefix, and every dxgi import
  of the game, its plugins (FidelityFX, XeSS, Streamline) and the prefix's D3D DLLs (including
  vkd3d-proton's `d3d12core.dll`) is one of them. All five are forwarded with their exact
  signatures, so the forwarding is complete. The game creates its swapchain through these
  factories; the proxy passes the calls straight through and never wraps the factory.
- `winmm.dll` has about 180 exports, and once a DLL named `winmm.dll` is loaded every module in
  the process that imports winmm binds to it, so each export would need a correct forwarder.
  That is more surface for no gain.

The real `dxgi.dll` is loaded from `GetSystemDirectoryW()` on the first forwarded call, as the
Death Stranding 2 `version.dll` does.

## Build

```bash
tools/build-win.sh --alters            # dist/games/the-alters/dxgi.dll
tools/build-win.sh --alters --dry-run  # print the commands only
```

Run it inside the build container (`$FLAT3D_BUILD_BOX`) after `tools/build-win.sh --fetch-sdk`.
The math in `include/alters/stereo_math.hpp` is tested on the host by
`tools/re/test_alters_stereo.py`, which `tools/check.sh` runs.

## Install and launch

Copy into `The Alters/TheAlters/Binaries/Win64/` (beside `TheAlters-Win64-Shipping.exe`):

- `dist/games/the-alters/dxgi.dll`
- `games/the-alters/flat3d-alters.ini` (optional; defaults apply without it)

Steam launch options:

```text
WINEDLLOVERRIDES="dxgi=n,b" %command% -emulatestereo -windowed -ResX=3840 -ResY=1080
```

Proton already prefers a native `dxgi.dll` (DXVK's), so the override only makes the choice
explicit. To uninstall, delete `dxgi.dll` from the game folder.

## Settings (`flat3d-alters.ini`) and keys

| Key | Default | Meaning |
|---|---|---|
| `ipd_mm` | 64 | distance between the eye cameras (40 to 85 mm) |
| `convergence_m` | 3.0 | distance with zero disparity (0.3 to 100 m) |
| `enabled` | 1 | 0 leaves the built-in stereo device unchanged |
| `fov_from_game` | 1 | 1 uses the game camera's FOV per eye; 0 keeps the device's own FOV |
| `swap_eyes` | 0 | 1 starts with the eyes swapped |

- **F8** toggles 3D <-> 2D bypass: our slots forward to the original ones (our vtable stays installed).
- **F9** swaps the eyes.

Both keys take effect at the next eye pair: our slot 11 latches them when it is called for
view 0, and all four calls of that pair (slots 11 and 12, views 0 and 1) use the latched values.

## Log (`flat3d-alters.log`, beside the exe)

Attach, ini values, the GEngine wait, the device found, the vtable and slot RVAs, the patch,
the first eight calls to each slot (view index, location delta, FOV used, `M[0][0]`/`M[1][1]`/`M[2][0]`),
then a summary every 600 projection calls.
