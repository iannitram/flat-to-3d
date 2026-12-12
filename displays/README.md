# Display profiles

One file per stereoscopic display or 3D glasses model, in the same `key: value` syntax as
`recipes/README.md`, `headsets/README.md`, and `systems/README.md`: a line starting with `#` is a
comment, blank lines are skipped, and one pair of double quotes around a value is dropped. This
folder ships with the app, versioned with the code, and backs display state detection (`M34`, `M35`,
rulings 56, 57, 67, 68).

Files are named `<id>.display`, using lower-case letters, digits, and `-`, for example
`xreal-one-pro.display`. The engine reads `.display` files in this folder and ignores other files,
this README included.

## Three display states (`M35`, ruling 68)

The glasses act as a standard DisplayPort-over-USB-C monitor with no background daemon and no root
privileges. Because the Xreal One Pro reports identical EDID vendor (`MRG`), product (`0x4100`), and
monitor name (`XREAL One Pro`) in both 2D normal mode and Full SBS 3D mode (verified on hardware in
[device-log.md](../docs/notes/device-log.md)), the active mode is told from the connector's detailed
timings and mode list under `/sys/class/drm/card*-*`:

1. **Not connected:** no `connected` DRM connector matches `edid-vendor` + `edid-product` (or
   `edid-name`). During a 2D-to-3D mode switch in the glasses menu, the connector drops to
   `disconnected` for roughly `1.87 s` before re-enumerating.
2. **Connected in normal mode:** a matching connector is `connected` and its active or preferred
   detailed timing width equals `panel-width` (`1920x1080` at `60`, `90`, or `120 Hz`). Note that
   the glasses' Half SBS mode exposes an EDID byte-identical to 2D normal mode, so Flat to 3D
   requires **Full SBS** (`3840x1080`).
3. **Connected in 3D mode:** a matching connector is `connected` and exposes the Full SBS timing
   (`sbs-width` by `sbs-height`, `3840x1080` at `60 Hz`, `297.00 MHz` pixel clock), where the left
   `1920x1080` half feeds the left eye and the right `1920x1080` half feeds the right eye.

Reference parsing and connector classification code ported from `Sparky-OS/glasses-keeper` lives in
[third_party/xreal/README.md](../third_party/xreal/README.md).

## Keys

Every `.display` file defines these single-occurrence keys:

| Key | Meaning | Allowed value |
|---|---|---|
| `name` | Display name shown to the user | non-empty text |
| `edid-vendor` | Three-letter VESA PnP manufacturer ID from EDID bytes `8..10` | three uppercase ASCII letters, for example `MRG` |
| `edid-product` | Little-endian hex product code from EDID bytes `10..12` | four hex digits, for example `4100` |
| `edid-name` | Monitor name descriptor (`0xFC`) from the 128-byte base EDID | non-empty text, for example `XREAL One Pro` |
| `usb-id` | Primary USB composite `vendor:product` ID | four hex digits each, for example `3318:0436` |
| `panel-width` | Per-eye native panel width in pixels | whole number above 0 |
| `panel-height` | Per-eye native panel height in pixels | whole number above 0 |
| `normal-refresh-rates` | Refresh rates advertised in normal 2D mode, low to high, in Hz | whole numbers above 0 separated by `,` |
| `sbs-width` | Full side-by-side active width in 3D mode (`2 * panel-width`) | whole number above 0 |
| `sbs-height` | Full side-by-side active height in 3D mode | whole number above 0 |
| `sbs-refresh-rate` | Refresh rate in Full SBS 3D mode in Hz | whole number above 0 |
| `sbs-pixel-clock-khz` | Pixel clock of the Full SBS detailed timing in kHz | whole number above 0 |
| `mode-switch-method` | How 3D mode is toggled (`glasses-menu` when no host switch is verified) | `glasses-menu` |
| `mode-switch-menu` | On-device OSD path to reach Full SBS 3D mode | non-empty text |
| `mode-switch-drop-ms` | Observed USB-C DP hotplug disconnect duration during mode change, in ms | whole number above 0 |
| `anchor-in-3d` | Whether spatial screen anchoring, size, and distance work in 3D mode | `yes` or `no` |

Optional single keys:

| Key | Meaning | Allowed value |
|---|---|---|
| `usb-recovery-id` | Bootloader / recovery USB `vendor:product` ID | four hex digits each |
| `control-endpoint` | Read-only / settings TCP endpoint over USB CDC-NCM | `ip:port` |
| `field-of-view` | Maker's diagonal field of view in degrees | number above 0 and at most 180 |
| `field-of-view-note` | Source for `field-of-view` | non-empty text; required when `field-of-view` is set |

Repeatable known-problem blocks follow the same four-key structure as `systems/README.md`:
`known-problem`, `problem-summary`, `problem-workaround`, and `problem-status` (`open` or
`worked-around`).
