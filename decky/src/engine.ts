/**
 * @file Typed TypeScript RPC client wrapping `decky/main.py`'s `Plugin.engine` callable.
 *
 * `decky/main.py` appends `--json` once to every invocation, so command wrappers here must never
 * pass `--json` themselves. Contract test `crates/engine/tests/decky_face.rs` parses this file
 * directly to verify that every single-line CLI wrapper below parses cleanly through
 * `crates/engine/src/cli.rs::parse_any` when `main.py`'s trailing `--json` is appended.
 */
import { callable } from "@decky/api";
import type {
  ApiError,
  CollectionPlan,
  DoctorReport,
  ErrorCode,
  GameRow,
  LaunchText,
  LiveControlState,
  LogLines,
  StatusReport,
  SwitchState,
  XrayReport,
} from "./types";

export type { ApiError, ErrorCode };

/** Discriminated single-line JSON `Response<T>` envelope returned by `flat3d-inject --json`. */
export type Envelope<T> =
  | { ok: true; command: string; data: T }
  | { ok: false; command: string; error: ApiError };

/** Decky RPC handle bound to `Plugin.engine(args)` in `decky/main.py`. */
const call = callable<[args: string[]], Envelope<unknown>>("engine");

/**
 * Dispatches `args` to `flat3d-inject` via Decky's Python host, converting unexpected RPC bridge
 * exceptions into an `{ ok: false, error: { code: "io", ... } }` envelope so callers never need
 * separate `try`/`catch` blocks.
 */
export async function engine<T>(...args: string[]): Promise<Envelope<T>> {
  try {
    return (await call(args)) as Envelope<T>;
  } catch (e) {
    return { ok: false, command: args[0] ?? "", error: { code: "io", message: String(e) } };
  }
}

// Typed CLI command wrappers (kept one-line per declaration and free of the token "ex-port" in
// intervening comments so `crates/engine/tests/decky_face.rs` can slice each wrapper cleanly).
export const status = () => engine<StatusReport>("status");
export const rows = (filter?: string) => engine<GameRow[]>(...(filter ? ["rows", "--filter", filter] : ["rows"]));
export const setSwitch = (appid: number, on: boolean) => engine<SwitchState>("switch", "set", String(appid), on ? "on" : "off");
export const setControl = (appid: number, depth?: number, stereo3d?: boolean, sbs?: boolean) => engine<LiveControlState>("control", "set", String(appid), ...(depth !== undefined ? ["--depth", String(depth)] : []), ...(stereo3d !== undefined ? ["--stereo-3d", stereo3d ? "on" : "off"] : []), ...(sbs !== undefined ? ["--sbs", sbs ? "on" : "off"] : []));
export const setGlassesMode = (mode: "2d"|"3d") => engine<StatusReport>("glasses", "mode", mode);
export const launch = (verb: "add"|"remove", appid: number, options: string) => engine<LaunchText>("launch", verb, "--appid", String(appid), "--options", options);
export const doctor = () => engine<DoctorReport>("doctor");
export const collection = (current?: number[]) => engine<CollectionPlan>(...(current ? ["collection", "--current", current.join(",")] : ["collection"]));
export const logs = (limit: number) => engine<LogLines>("logs", "--limit", String(limit));
export const xray = (appid?: number, ceilingDeg?: number) => engine<XrayReport>("xray", ...(appid !== undefined ? ["--appid", String(appid)] : []), ...(ceilingDeg !== undefined ? ["--ceiling-deg", String(ceilingDeg)] : []));
