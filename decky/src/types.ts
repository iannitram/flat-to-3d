/**
 * @file TypeScript mirrors of the Rust JSON API structs in `crates/engine/src/api.rs` and
 * `crates/engine/src/face/rows.rs`.
 *
 * Locked by `crates/engine/tests/decky_face.rs` (`decky_error_codes_and_type_mirrors_match_rust`),
 * which parses each `interface` block `{ ... }` as `;`-delimited `field: type` entries (keep
 * JSDoc comments outside `{ ... }`).
 */

/** Glasses display state returned by `flat3d-inject status --json` (`"not-connected" | "normal" | "3d"`). */
export interface StatusReport {
  glasses: string;
  message: string;
}

/** Enriched per-game row returned by `flat3d-inject rows --json` for QAM toggle rendering. */
export interface GameRow {
  appid: number;
  name: string;
  status: string;
  status_label: string;
  status_colour: string;
  switch_on: boolean;
  plays_3d: boolean;
  flat_reason: string | null;
}

/** Rewritten Steam launch-options string returned by `flat3d-inject launch add|remove`. */
export interface LaunchText { options: string; }

/** Desired membership and add/remove diff for the `"3D Ready"` Steam collection. */
export interface CollectionPlan { name: string; wanted: number[]; add: number[]; remove: number[]; }

/** Recent `run.log` lines (newest first) and pre-joined text returned by `flat3d-inject logs`. */
export interface LogLines { lines: string[]; text: string; }

/** Persisted per-game 3D switch state (`~/.config/flat3d/settings`) returned by `switch get|set`. */
export interface SwitchState { appid: number; on: boolean; }

/** Individual readiness probe inside a `DoctorReport`, carrying a runnable `fix` when `ok` is false. */
export interface DoctorCheck { name: string; ok: boolean; detail: string; fix: string; }

/** Aggregated diagnostic report returned by `flat3d-inject doctor --json`. */
export interface DoctorReport { checks: DoctorCheck[]; ok: boolean; }
