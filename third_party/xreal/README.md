# Xreal One Pro EDID, USB ID, and Control Protocol References (`#431`)

Reference implementations and hardware tables imported from three license-compatible peers to back
`displays/xreal-one-pro.display` and the `X2` glasses-state detector (`crates/engine`).

## Imported files and provenance

| File | Source repo & commit | License | Credit | Purpose |
|---|---|---|---|---|
| `edid_detect.rs` | `Sparky-OS/glasses-keeper` @ `c5da2647f57dbf89726ded20f642e4f30c668927` (`src/edid.zig`, `src/glasses.zig`, `src/decision.zig`) | `GPL-3.0` | Daniel Campos Ramos (`Sparky-OS`) | Dependency-free Rust port of VESA 128-byte base E-EDID parsing + Linux `/sys/class/drm` connector scan classifying `NotConnected`, `ConnectedNormal`, and `Connected3dFullSbs` |
| `stereo-glasses.json` | `Sparky-OS/glasses-keeper` @ `c5da2647f57dbf89726ded20f642e4f30c668927` (`data/stereo-glasses.json`) | `GPL-3.0` | Daniel Campos Ramos (`Sparky-OS`) | Known XR glasses EDID PnP vendor/product/name catalog (`MRG:0x4100` Xreal One Pro, `XRL`, ` VIT`, `ROK`) |
| `usb_device_ids.rs` | `MarkPronkin/unbound-protocol` @ `77bc610eca37b96a2cc80570c9eac9b20c61024d` (`src/device.rs`) | `MIT` | Mark Pronin (`MarkPronkin`) and Unbound Protocol contributors | USB VID `0x3318` and PID table (`0x0436` One Pro, `0x0435` recovery, `0x0438` One, `0x043e` One S, `0x0444` One Pro Plus) and TCP ports (`52999` control, `52998` IMU) |
| `xreal_one_protocol.py` | `btolfa/xreal-deck` @ `1efb294a500a4e53d16d54d3f0b6fe8fe35d6a10` (`py_modules/xreal_one.py`) | `MIT` | `btolfa` | Async TCP client (`169.254.2.1:52999`) for Xreal One Pro settings (brightness, electrochromic dimmer, spatial mode, stabilizer, ultrawide, recenter); Python 3.12 exception tuple syntax normalized |

## Key hardware findings for `X2` (`#431`)

1. **EDID timings are the sole authoritative 2D vs Full SBS 3D signal:**
   - Both `Sparky-OS/glasses-keeper` and our captured hardware dumps (`docs/notes/evidence/2026-12-06-glasses/`) confirm that `MRG` / `0x4100` / `"XREAL One Pro"` stay identical across modes.
   - Normal 2D mode advertises three `1920x1080` detailed timings (`90`, `60`, `120 Hz`). Half SBS advertises the exact same 128 bytes.
   - Full SBS 3D mode advertises one `3840x1080` detailed timing at `60.00 Hz` (`297.00 MHz` pixel clock, raw DTD clock `29700` in 10 kHz units).
2. **No verified software command switches Full SBS 3D mode:**
   - Neither `btolfa/xreal-deck` (tested on Xreal One Pro firmware `1.9.1.20260820191100`) nor `MarkPronkin/unbound-protocol` nor `Sparky-OS/glasses-keeper` has a verified host command to toggle Full SBS 3D mode over `169.254.2.1:52999`. The user switches modes on the glasses (`Double-click X -> Spatial Screen -> 3D Mode -> Full SBS`), causing a `1.87 s` DP connector disconnect before `3840x1080@60` appears.
3. **Wiring into `crates/engine` (`X2`):**
   - Lift `parse_edid`, `classify_connector`, and `detect_xreal_state_in_sysfs` from `edid_detect.rs` into `crates/engine/src/displays.rs` (or `crates/engine/src/glasses.rs`), reading `displays/xreal-one-pro.display` for expected `edid-vendor`, `edid-product`, `panel-width`, and `sbs-width`.
   - Expose the three states through `flat3d-inject status` and the Decky / desktop UI with zero root privileges and zero background services.
