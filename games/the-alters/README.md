# The Alters (`steam:1601570`, Unreal Engine 5, DX12) — `dxgi.dll` stereo proxy (#490)

Full side-by-side stereo, 3840x1080 (1920x1080 per eye), for Xreal glasses. Two real views are
rendered in every frame; there is no alternate-eye rendering (ruling 78).

Launched with `-emulatestereo`, Unreal Engine 5 creates its built-in `FFakeStereoRenderingDevice`
and already draws two views per frame side by side. This first milestone replaces that device's
eye offset and projection with ours. Everything else (view rects, render targets, the swapchain)
stays the engine's own.

## What the proxy does

1. `DllMain` checks that the process is `TheAlters-Win64-Shipping.exe` (other processes only get
   forwarding), clears `flat3d-alters.log` and starts a worker thread. Nothing is read or patched
   under the loader lock.
2. The worker reads `flat3d-alters.ini`, checks the build (the GEngine RVA lies in `.data`; the
   `GetProjectionData` return RVA lies in `.text` right after a `call rbx`), then polls
   `*(GEngine + 0xfa8)`, the engine's stereo device, every 50 ms for up to 10 minutes, logging
   progress every 10 s.
3. When the device appears, it copies the vtable the object actually has (every slot that points
   into `.text`, at least 24, plus the RTTI locator in front), checks the first bytes of slot 11
   and slot 12 against this build, replaces both slots in the copy, and writes the copy's address
   into the object's first qword. If any check fails, it logs why and changes nothing: the game
   keeps running flat, or with the built-in stereo.
4. **Slot 11, `CalculateStereoViewOffset`:** for view 0 (left) and view 1 (right), the view
   location moves by `R · (0, ∓ipd/2, 0)`, with `R` built from the `FRotator` the way
   `FRotationMatrix` builds it and `ipd` in Unreal units (`ipd_mm / 1000 · WorldToMeters`).
   Parallel cameras: the rotation is not changed. Any other view index goes to the original.
   When called from `ULocalPlayer::GetProjectionData`, it records the game camera's FOV
   (`FMinimalViewInfo.FOV`, the float 0x18 bytes after the rotation) for that eye.
5. **Slot 12, `GetStereoProjectionMatrix`:** calls the original (reversed-Z, infinite far), then,
   if a usable game FOV (finite, 20 to 170 degrees) was recorded, rebuilds `M[0][0] = 1/tan(fov/2)`
   and `M[1][1] = M[0][0] · W/H` (W/H taken from the original as `M[1][1] / M[0][0]`), and sets the off-axis
   convergence term `M[2][0] = ∓M[0][0] · (ipd/2) / convergence` (left minus, right plus). The
   original ignores the view index; ours uses it.

The GEngine RVA (`0x9d26990`) and the `GetProjectionData` return RVA (`0x3a38905`) are fixed
addresses for one build of `TheAlters-Win64-Shipping.exe` (171,967,896 bytes); the research step
under ruling 52 still owes byte patterns for them. The slot functions are found through the live
vtable, not fixed addresses, and their prologues are checked before anything is written.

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

- **F9** toggles between our vtable and the original one (a single pointer write).
- **F8** swaps the eyes.

## Log (`flat3d-alters.log`, beside the exe)

Attach, ini values, the GEngine wait, the device found, the vtable and slot RVAs, the patch,
the first eight calls to each slot (view index, location delta, FOV used, `M[0][0]`/`M[1][1]`/`M[2][0]`),
then a summary every 600 projection calls.
