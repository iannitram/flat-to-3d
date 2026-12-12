/**
 * Steam `"3D Ready"` library collection synchronization (`window.collectionStore`).
 *
 * Architectural Role
 * ------------------
 * Maintains a live user-tag collection named `"3D Ready"` in Steam's Game Mode library containing
 * the installed games ready for 3D play (SPEC M30), without ever touching cover art or non-Flat-to-3D
 * collections:
 * 1. Looks up the existing collection by user tag (`GetCollectionIDByUserTag(name)`) in Steam's
 *    in-memory `collectionStore`, or creates a fresh unsaved collection (`NewUnsavedCollection`) if
 *    none exists yet.
 * 2. Sends the collection's current `apps.keys()` appids to `flat3d-inject collection --current ...`
 *    so the **Rust engine** computes the authoritative `wanted`, `add`, and `remove` sets.
 * 3. Maps `add` and `remove` appids to Steam `AppOverview` objects (`GetAppOverviewByAppID`,
 *    filtering out any `undefined`/`null` entries for apps Steam hasn't indexed yet) and calls
 *    `c.AddApps(...)`, `c.RemoveApps(...)`, and `await c.Save()` *only* when the diff is non-empty.
 *
 * Concurrency & Edge Cases
 * ------------------------
 * - `inflight` coalesces overlapping calls (such as `index.tsx` boot sync racing with `panel.tsx`
 *   mount sync) onto a single Promise, returning the identical `CollectionPlan` object reference so
 *   `syncLaunchOptions(plan)` in `launch.ts` also deduplicates its follow-up pass.
 * - `name` starts as `"3D Ready"` and updates from `r.data.name` so the engine's `COLLECTION_NAME`
 *   remains the single source of truth.
 * - Note: if a `window.collectionStore` call throws synchronously/asynchronously, the returned
 *   promise rejects (caught in `index.tsx` and mapped to an `"io"` `ApiError` in `panel.tsx`).
 * - Status: **Stays in 1.0** (zero X1 Quest/link dependencies; roadmap step A1 `#432` updates the
 *   engine side so `wanted` also reflects each game's 3D switch).
 */
import { collection, type ApiError } from "./engine";
import type { CollectionPlan } from "./types";

/** Last known collection display name (seeded to `"3D Ready"`, refreshed from `CollectionPlan.name`). */
let name = "3D Ready";

/** Single-flight promise guard shared between load-time (`index.tsx`) and panel-mount (`panel.tsx`) syncs. */
let inflight: Promise<CollectionPlan | ApiError> | null = null;

/**
 * Reconciles Steam's `"3D Ready"` collection against the Rust engine's `collection` diff plan,
 * coalescing concurrent callers onto any already-running sync pass.
 */
export function syncCollection(): Promise<CollectionPlan | ApiError> {
  if (!inflight) {
    inflight = runSync().finally(() => {
      inflight = null;
    });
  }
  return inflight;
}

/**
 * Performs one end-to-end collection read, Rust diff query, and conditional `collectionStore` save.
 */
async function runSync(): Promise<CollectionPlan | ApiError> {
  const { collectionStore, appStore } = window;
  const id = collectionStore.GetCollectionIDByUserTag(name);
  const c =
    (id ? collectionStore.GetCollection(id) : null) ??
    collectionStore.NewUnsavedCollection(
      name,
      undefined as unknown as Parameters<
        typeof collectionStore.NewUnsavedCollection
      >[1],
      [],
    );
  const r = await collection(Array.from(c.apps.keys()));
  if (!r.ok) return r.error;

  name = r.data.name;
  const ov = (ids: number[]) =>
    ids
      .map((i) => appStore.GetAppOverviewByAppID(i))
      .filter((o): o is NonNullable<typeof o> => !!o);

  if (r.data.add.length + r.data.remove.length > 0) {
    c.AddApps(ov(r.data.add));
    c.RemoveApps(ov(r.data.remove));
    await c.Save();
  }
  return r.data;
}
