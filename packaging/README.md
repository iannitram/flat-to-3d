# Download pins and packaging

`pins` is the repository's source table for binary fetches. Each non-comment line is `key.field: value`; `#` comments occupy whole lines and inline comments are not allowed. Fetch keys declare `fetch: auto` or `fetch: manual`. Automatic keys include `version`, `url`, `size`, `sha256` and `license`. A manual key includes `page` and `license`. `crate.*` and `npm.*` lines are version lists, not fetch keys.

Unknown source metadata stays `TBD-at-pin`; this is not a usable checksum. An automatic row may keep a TBD URL or size only while its sha is TBD. `pin.sh` refuses a TBD URL and names its page so the owner can fill the source before pinning. Pages not available from the approved release metadata are also marked TBD for owner follow-up.

Run `packaging/pin.sh <key>` to fetch one automatic asset into the user cache, verify its size/checksum and (when GitHub supplies it) release digest, and record the SHA, discovered size, and pin date. It never extracts or runs the downloaded file. It prints a diff-stat reminder for review. A known hexadecimal SHA requires `--check`; `--check` verifies without writing. `--dry-run` prints the would-be pin lines without editing. `--file` uses a local file instead of a download for controlled tests. Local test fixtures may enable `PIN_ALLOW_FILE=1`; normal operation accepts only HTTPS URLs. `--all-tbd` attempts every automatic row whose SHA is still TBD.

Exit codes: `0` success, `2` bad usage/pins/key, `3` unavailable or disallowed source, `4` integrity mismatch, `5` already pinned. Every exit emits a stable `pin:` token and fix hint. Network and GitHub CLI failures are retryable; integrity mismatches are not.

The application fetches files for the user's own installation. The repository does not redistribute third-party binaries.

## Release packages

`build-appimage.sh` packs `flat3d-app`, `flat3d-inject`, `flat3d-run`, `recipes/`, `displays/` and `systems/` into `dist/Flat_to_3D-x86_64.AppImage`. `build-decky.sh` packs the Game Mode QAM frontend, `main.py` shim, `flat3d-inject`, `flat3d-run`, `recipes/`, `displays/` and `systems/` into `dist/flat-to-3d.zip`. No background daemon or root rule is installed.

Before running `flat3d-inject uninstall`, shut Steam down. Steam rewrites `localconfig.vdf` when it exits and can undo the launch-options cleanup if it is still running.
