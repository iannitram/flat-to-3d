/**
 * @file Quick Access Menu (QAM) React panel for SteamOS Game Mode.
 *
 * Renders top-to-bottom (`#439`):
 * 1. Live stereoscopic glasses display state (`not-connected`, `normal`, `3d`) and status message.
 * 2. Any transient poll errors or Steam collection/launch-option synchronization errors.
 * 3. Installed `works-now` games with per-game 3D switches (keeping switched-off games visible so
 *    they can be toggled back on), or a concise empty-state notice when none are installed.
 *
 * Polls `status` and `rows("works-now")` every 2 seconds while the drawer is open, serializing
 * overlapping polls through `polling.current` and guarding post-unmount state writes with
 * `mounted.current`.
 */
import {
  Field,
  PanelSection,
  PanelSectionRow,
  SliderField,
  ToggleField,
} from "@decky/ui";
import { useEffect, useRef, useState, type JSX } from "react";
import {
  rows,
  setControl,
  setSwitch,
  status,
  type ApiError,
} from "./engine";
import type { GameRow, GlassesState, StatusReport } from "./types";
import { syncCollection } from "./collection";
import { syncLaunchOptions } from "./launch";

/** Header labels keyed by every canonical `GlassesState` wire variant from `api.rs`. */
const GLASSES_LABELS: Record<GlassesState, string> = {
  "not-connected": "Glasses: not-connected",
  normal: "Glasses: normal",
  "3d": "Glasses: 3d",
};

/** Root QAM panel component rendered inside Decky's drawer. */
export function Content(): JSX.Element {
  const [glassesStatus, setGlassesStatus] = useState<StatusReport | null>(null);
  const [games, setGames] = useState<GameRow[] | null>(null);
  const [errors, setErrors] = useState<ApiError[]>([]);
  const [pollErrors, setPollErrors] = useState<ApiError[]>([]);

  const mounted = useRef(true);
  const polling = useRef<Promise<void> | null>(null);

  /** Reconciles the engine-managed Steam library collection and `flat3d-run` launch options. */
  const syncSteam = () => {
    void syncCollection()
      .then((plan) => ("code" in plan ? [plan] : syncLaunchOptions(plan)))
      .catch((e): ApiError[] => [{ code: "io", message: String(e) }])
      .then((syncErrors) => {
        if (mounted.current && syncErrors.length > 0) {
          setErrors((current) => [...current, ...syncErrors]);
        }
      });
  };

  /** Fetches `status` and `rows("works-now")` concurrently and replaces `pollErrors` atomically. */
  const poll = async () => {
    const [statusResult, rowsResult] = await Promise.all([
      status(),
      rows("works-now"),
    ]);
    if (!mounted.current) return;
    const nextErrors: ApiError[] = [];
    if (statusResult.ok) setGlassesStatus(statusResult.data);
    else nextErrors.push(statusResult.error);
    if (rowsResult.ok) {
      setGames(rowsResult.data.filter((row) => row.status === "works-now"));
    } else {
      nextErrors.push(rowsResult.error);
    }
    setPollErrors(nextErrors);
  };

  /**
   * Serializes status/row refreshes so a slow subprocess call cannot overlap with the 2 s timer.
   * Passing `again = true` (after toggling a switch) waits for any in-flight poll and runs one
   * fresh pass immediately afterward so the UI reflects the newly persisted switch.
   */
  const refresh = async (again = false) => {
    if (polling.current) {
      await polling.current;
      if (!again) return;
    }
    if (!mounted.current || polling.current) return;
    const p = poll().finally(() => {
      polling.current = null;
    });
    polling.current = p;
    await p;
  };

  useEffect(() => {
    mounted.current = true;
    void refresh();
    const timer = window.setInterval(() => void refresh(), 2000);
    syncSteam();
    return () => {
      mounted.current = false;
      window.clearInterval(timer);
    };
  }, []);

  /** Persists a per-game 3D toggle (`switch set <appid> on|off`), reloads rows, and syncs Steam. */
  const runSwitch = async (row: GameRow, on: boolean) => {
    const result = await setSwitch(row.appid, on);
    if (!mounted.current) return;
    if (!result.ok) {
      setErrors((current) => [...current, result.error]);
    } else {
      syncSteam();
    }
    await refresh(true);
  };

  /** Persists live depth / 3D / SBS controls (`control set <appid> ...`) and reloads rows. */
  const runControl = async (
    row: GameRow,
    depth?: number,
    stereo3d?: boolean,
    sbs?: boolean,
  ) => {
    const result = await setControl(row.appid, depth, stereo3d, sbs);
    if (!mounted.current) return;
    if (!result.ok) {
      setErrors((current) => [...current, result.error]);
    }
    await refresh(true);
  };

  return (
    <PanelSection>
      {glassesStatus ? (
        <Field
          label={GLASSES_LABELS[glassesStatus.glasses]}
          description={glassesStatus.message}
        />
      ) : (
        <Field label="Flat to 3D" description="Loading…" />
      )}
      {[...pollErrors, ...errors].map((error, i) => (
        <Field
          key={`${error.code}-${i}`}
          label={error.code}
          description={error.message}
        />
      ))}
      {games !== null && games.length === 0 ? (
        <Field
          label="Games"
          description="No supported 3D games installed."
        />
      ) : (
        (games ?? []).map((row) => (
          <div key={row.appid}>
            <PanelSectionRow>
              <ToggleField
                label={row.name}
                description={row.flat_reason ?? row.status_label}
                checked={row.switch_on}
                onChange={(on) => void runSwitch(row, on)}
              />
            </PanelSectionRow>
            <PanelSectionRow>
              <SliderField
                label="Depth"
                description={`Saved: ${row.depth}`}
                value={row.depth}
                min={row.depth_min}
                max={row.depth_max}
                step={1}
                showValue
                onChange={(depth) => void runControl(row, depth)}
              />
            </PanelSectionRow>
            <PanelSectionRow>
              <ToggleField
                label="3D"
                checked={row.stereo_3d}
                onChange={(on) => void runControl(row, undefined, on)}
              />
            </PanelSectionRow>
            <PanelSectionRow>
              <ToggleField
                label="SBS"
                checked={row.sbs}
                onChange={(on) => void runControl(row, undefined, undefined, on)}
              />
            </PanelSectionRow>
          </div>
        ))
      )}
    </PanelSection>
  );
}
