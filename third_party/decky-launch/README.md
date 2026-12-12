# Decky Launch-Option & SteamOS VDF Plumbing Audit (`M30`, `#439`)

Comparison of `Wurielle/decky-launch-options` @ `8a490b49f2e9ca99a756860b369d9e974b3d6b0c` (`MIT`,
credit: `Wurielle`) and `SheffeyG/CheatDeck` @ `4752759d0df707d1fc5203b4db6c6de0f7e2bdd0`
(`GPL-3.0`, credit: `Alan / SheffeyG`) against Flat to 3D's `decky/src/launch.ts`,
`crates/engine/src/launch_options.rs`, and `crates/engine/src/steam.rs`.

## What Flat to 3D already covers better (skipped)

1. **Quote-aware `%command%` composition & surgical removal (`crates/engine/src/launch_options.rs`):**
   - `CheatDeck` (`src/utils/launchoptions.ts`) parses `ENV=val ... %command% args` with a simple
     regex that breaks on quoted paths with spaces or existing wrapper chains.
   - Our `crates/engine/src/launch_options.rs` already tokenizes shell quotes, preserves leading
     `ENV=val` assignments and existing wrappers (such as `mangohud`), inserts `flat3d-run %command%`
     idempotently, and strips only our wrapper on undo—backed by exhaustive Rust unit tests. Nothing
     from `CheatDeck` was imported.
2. **Offline `localconfig.vdf` resilience & backup (`crates/engine/src/steam.rs`):**
   - `decky-launch-options` (`py_modules/vdf_Scan.py`) re-serializes `localconfig.vdf` in Python when
     backing up launch options.
   - Our `crates/engine/src/steam.rs` already records atomic `LaunchRecord` JSON backups before
     touching options and performs surgical byte-span edits on `localconfig.vdf` so Valve's custom
     formatting and sibling keys are untouched. The Python VDF module was skipped.

## One genuine SteamOS Game Mode race-condition helper imported (`app-launch-options.ts`)

In `decky/src/launch.ts`, `applyLaunchOption` currently awaits
`SteamClient.Apps.SetAppLaunchOptions(appid, next)` and returns immediately. Upstream
`Wurielle/decky-launch-options` (`src/utils/app-launch-options.ts`, staged here) documents and
solves two real Steam Client CEF quirks on SteamOS Game Mode:

1. **Propagation lag before Play:** `SetAppLaunchOptions(appId, value)` resolves *before* Steam's
   internal `AppStore` updates `details.strLaunchOptions`; if the user presses **Play** immediately
   after enabling 3D, Steam can launch without `flat3d-run %command%` unless the plugin waits for
   `RegisterForAppDetails(appId, cb)` to observe `details.strLaunchOptions === next` (with a short
   bounded timeout).
2. **Synchronous callback trap in `RegisterForAppDetails`:** Steam's `RegisterForAppDetails` can
   invoke its callback synchronously *before* returning `{ unregister() }`. Calling
   `registration.unregister()` directly inside the callback throws a `ReferenceError` / `undefined`
   unless deferred with `queueMicrotask(() => registration?.unregister())`.

`decky/src/launch.ts` can adopt `waitForLaunchOptionsPropagation` directly during the `#439` Game
Mode check if fast toggle-then-Play races reproduce on device.
