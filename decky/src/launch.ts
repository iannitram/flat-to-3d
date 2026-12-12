/**
 * @file Synchronizes Steam per-game launch options (`flat3d-run %command%`) in Game Mode.
 *
 * Uses Steam's live in-memory `window.appDetailsStore` and `window.SteamClient.Apps` APIs rather
 * than editing `localconfig.vdf` behind a running Steam client (which Steam would overwrite on
 * shutdown). Actual string rewriting and uninstall backup recording (`launch-options/<appid>.json`)
 * are delegated to `flat3d-inject launch add|remove` in Rust so quoting rules exist in one place.
 */
import { launch, type ApiError } from "./engine";
import type { CollectionPlan } from "./types";

/**
 * In-flight deduplication guard keyed by `CollectionPlan` reference so the plugin load-time sync
 * (`index.tsx`) and QAM mount sync (`panel.tsx`) share a single pass instead of racing on the same
 * app's launch options.
 */
let inflight: { plan: CollectionPlan; done: Promise<ApiError[]> } | null = null;

/**
 * Ensures every appid in `plan.wanted` carries the `flat3d-run` launch wrapper and every appid in
 * `plan.remove` has `flat3d-run` stripped while preserving user flags (e.g. `MANGOHUD=1`).
 */
export function syncLaunchOptions(plan: CollectionPlan): Promise<ApiError[]> {
  if (inflight?.plan !== plan) {
    const done = runSync(plan).finally(() => {
      if (inflight?.done === done) inflight = null;
    });
    inflight = { plan, done };
  }
  return inflight.done;
}

/** Runs `syncOne` sequentially across `wanted` (`"add"`) and `remove` (`"remove"`), collecting errors. */
async function runSync(plan: CollectionPlan): Promise<ApiError[]> {
  const errors: ApiError[] = [];
  for (const id of plan.wanted) await syncOne(id, "add", errors);
  for (const id of plan.remove) await syncOne(id, "remove", errors);
  return errors;
}

/**
 * Synchronizes launch options for a single Steam `id`.
 *
 * Requests fresh app details from Steam first, computes the rewritten string via the Rust CLI, and
 * calls `SetAppLaunchOptions` only when the string actually changed to avoid dirtying Steam cloud
 * config unnecessarily. Any Steam IPC exception is captured as an `"io"` `ApiError` so remaining
 * games still sync.
 */
async function syncOne(
  id: number,
  verb: "add" | "remove",
  errors: ApiError[],
): Promise<void> {
  const { appDetailsStore, SteamClient } = window;
  try {
    await appDetailsStore.RequestAppDetails(id);
    const cur = appDetailsStore.GetAppDetails(id)?.strLaunchOptions ?? "";
    const r = await launch(verb, id, cur);
    if (!r.ok) {
      errors.push(r.error);
    } else if (r.data.options !== cur) {
      SteamClient.Apps.SetAppLaunchOptions(id, r.data.options);
    }
  } catch (e) {
    errors.push({ code: "io", message: String(e) });
  }
}
