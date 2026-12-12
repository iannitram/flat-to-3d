/**
 * @file Typed TypeScript RPC client wrapping `decky/main.py`'s `Plugin.engine` callable.
 *
 * Contract test `crates/engine/tests/decky_face.rs` parses this file directly to lock `ErrorCode`
 * against `crates/engine/src/api.rs::ERROR_CODES` and to verify that every single-line CLI wrapper
 * below parses cleanly through `crates/engine/src/cli.rs::parse_any`.
 */
import { callable } from "@decky/api";
import type {
  CollectionPlan, DoctorReport, GameRow, LaunchText,
  LogLines, StatusReport, SwitchState,
} from "./types";

/** Frozen 8-code error vocabulary shared with `crates/engine/src/api.rs::ERROR_CODES`. */
export type ErrorCode = "usage"|"not-built"|"not-found"|"bad-recipe"|"refused"|"link-not-ready"|"command-failed"|"io";
/** Structured error payload carried on `ok: false` responses. */
export interface ApiError { code: ErrorCode; message: string }
/** Discriminated single-line JSON `Response<T>` envelope returned by `flat3d-inject --json`. */
export type Envelope<T> = { ok: true; command: string; data: T } | { ok: false; command: string; error: ApiError };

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
export const rows = () => engine<GameRow[]>("rows");
export const setSwitch = (appid: number, on: boolean) => engine<SwitchState>("switch", "set", String(appid), on ? "on" : "off");
export const launch = (verb: "add"|"remove", appid: number, options: string) => engine<LaunchText>("launch", verb, "--json", "--appid", String(appid), "--options", options);
export const doctor = () => engine<DoctorReport>("doctor");
export const collection = (current?: number[]) => engine<CollectionPlan>(...(current ? ["collection", "--current", current.join(",")] : ["collection"]));
export const logs = (limit: number) => engine<LogLines>("logs", "--limit", String(limit));
