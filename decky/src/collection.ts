/**
 * @file Steam library collection synchronization (`window.collectionStore`).
 *
 * Architectural Role
 * ------------------
 * Maintains a live user-tag collection in Steam's Game Mode library whose canonical display name
 * and membership come strictly from the Rust engine (`flat3d-inject collection`), without ever
 * hard-coding the collection title in TypeScript or touching cover art or unrelated collections:
 * 1. On the first pass (`cachedName === null`), queries `collection()` with no snapshot so the
 *    Rust engine supplies the authoritative `CollectionPlan.name`.
 * 2. Looks up the existing collection by user tag (`GetCollectionIDByUserTag`) in Steam's in-memory
 *    `collectionStore`, or creates a fresh unsaved collection (`NewUnsavedCollection`) if none
 *    exists yet.
 * 3. Sends the collection's current `apps.keys()` appids to `flat3d-inject collection --current ...`
 *    so the Rust engine computes the exact `wanted`, `add`, and `remove` sets.
 * 4. Maps `add` and `remove` appids to Steam `AppOverview` objects (`GetAppOverviewByAppID`,
 *    filtering out any `undefined`/`null` entries for apps Steam has not indexed yet) and calls
 *    `c.AddApps(...)`, `c.RemoveApps(...)`, and `await c.Save()` *only* when the diff is non-empty.
 *
 * Concurrency & Edge Cases
 * ------------------------
 * - `inflight` coalesces overlapping calls (such as `index.tsx` boot sync racing with `panel.tsx`
 *   mount sync) onto a single Promise, returning the identical `CollectionPlan` object reference so
 *   `syncLaunchOptions(plan)` in `launch.ts` also deduplicates its follow-up pass.
 * - If a `window.collectionStore` call throws, the returned promise rejects (caught in `index.tsx`
 *   and mapped to an `"io"` `ApiError` in `panel.tsx`).
 */
import { collection, type ApiError } from "./engine";
import type { CollectionPlan } from "./types";

/** Cached collection display name obtained exclusively from `CollectionPlan.name` in the Rust engine. */
let cachedName: string | null = null;

/** Single-flight promise guard shared between load-time (`index.tsx`) and panel-mount (`panel.tsx`) syncs. */
let inflight: Promise<CollectionPlan | ApiError> | null = null;

/**
 * Reconciles the engine-managed Steam library collection against the Rust engine's `collection`
 * diff plan, coalescing concurrent callers onto any already-running sync pass.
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
 * Performs one end-to-end engine name lookup (if uncached), Steam collection read, Rust diff query,
 * and conditional `collectionStore` save.
 */
async function runSync(): Promise<CollectionPlan | ApiError> {
  let collectionName = cachedName;
  if (collectionName === null) {
    const initial = await collection();
    if (!initial.ok) return initial.error;
    collectionName = initial.data.name;
    cachedName = collectionName;
  }

  const { collectionStore, appStore } = window;
  const id = collectionStore.GetCollectionIDByUserTag(collectionName);
  const c =
    (id ? collectionStore.GetCollection(id) : null) ??
    collectionStore.NewUnsavedCollection(
      collectionName,
      undefined as unknown as Parameters<
        typeof collectionStore.NewUnsavedCollection
      >[1],
      [],
    );
  const currentIds = Array.from(c.apps.keys());
  const r = await collection(currentIds);
  if (!r.ok) return r.error;

  cachedName = r.data.name;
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
