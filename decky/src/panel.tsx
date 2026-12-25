/**
 * @file Quick Access Menu (QAM) React panel for SteamOS Game Mode (`Dimensions`, `#553`).
 *
 * Renders top-to-bottom:
 * 1. Live stereoscopic glasses display state (`not-connected`, `normal`, `3d`), status message, and
 *    1-click USB `2D <-> 3D` display-mode quick toggle when connected.
 * 2. Any transient poll errors or Steam collection/launch-option synchronization errors.
 * 3. Installed `works-now` games (retaining switched-off titles so they can be toggled back on) plus
 *    any opted-in `In-progress` (`build`) games, each with a single unified `3D` toggle, one `Depth`
 *    slider, and Stereo Comfort X-Ray analysis.
 */
import {
  ButtonItem,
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
  setGlassesMode,
  setSwitch,
  status,
  xray,
  type ApiError,
} from "./engine";
import type {
  ComfortVerdict,
  GameRow,
  GlassesState,
  StatusReport,
  XrayReport,
} from "./types";
import { syncCollection } from "./collection";
import { syncLaunchOptions } from "./launch";

/** Header labels keyed by every canonical `GlassesState` wire variant from `api.rs`. */
const GLASSES_LABELS: Record<GlassesState, string> = {
  "not-connected": "Glasses: not-connected",
  normal: "Glasses: 2D (normal)",
  "3d": "Glasses: 3D (Full-SBS)",
};

/** Human-readable labels and accent colors keyed by every canonical `ComfortVerdict` variant. */
const VERDICT_META: Record<ComfortVerdict, { label: string; color: string }> = {
  comfortable: { label: "Comfortable", color: "#2e9e5b" },
  "near-limit": { label: "Near limit", color: "#d99b26" },
  diverged: { label: "Diverged", color: "#d94444" },
  "swapped-eyes": { label: "Swapped eyes", color: "#d94444" },
  desynced: { label: "Desynced", color: "#9b59b6" },
};

/** Per-game Stereo Comfort X-Ray UI state. */
interface XrayState {
  loading: boolean;
  report: XrayReport | null;
  error: string | null;
}

const formatXrayError = (error: ApiError): string =>
  error.code === "not-found"
    ? "No Steam screenshot found — press Steam + R1 in-game first"
    : error.message;

const currentRunningAppId = (): number => {
  const uiStore = (
    window as unknown as { SteamUIStore?: { MainRunningAppID?: number } }
  ).SteamUIStore;
  return Number(uiStore?.MainRunningAppID ?? 0);
};

/** Root QAM panel component rendered inside Decky's drawer. */
export function Content(): JSX.Element {
  const [glassesStatus, setGlassesStatus] = useState<StatusReport | null>(null);
  const [switchingGlasses, setSwitchingGlasses] = useState(false);
  const [games, setGames] = useState<GameRow[] | null>(null);
  const [errors, setErrors] = useState<ApiError[]>([]);
  const [pollErrors, setPollErrors] = useState<ApiError[]>([]);
  const [xrayByApp, setXrayByApp] = useState<Record<number, XrayState>>({});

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

  /** Fetches `status` and `rows("all")` concurrently and replaces `pollErrors` atomically. */
  const poll = async () => {
    const [statusResult, rowsResult] = await Promise.all([
      status(),
      rows("all"),
    ]);
    if (!mounted.current) return;
    const nextErrors: ApiError[] = [];
    if (statusResult.ok) setGlassesStatus(statusResult.data);
    else nextErrors.push(statusResult.error);
    if (rowsResult.ok) {
      setGames(
        rowsResult.data.filter(
          (row) =>
            row.status === "works-now" ||
            (row.status === "build" && row.switch_on),
        ),
      );
    } else {
      nextErrors.push(rowsResult.error);
    }
    setPollErrors(nextErrors);
  };

  /** Serializes status/row refreshes so a slow subprocess call cannot overlap with the timer. */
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
    const timer = window.setInterval(() => void refresh(), 1500);
    syncSteam();
    return () => {
      mounted.current = false;
      window.clearInterval(timer);
    };
  }, []);

  /** Switches connected Xreal glasses between 2D and Full-SBS 3D over USB. */
  const toggleGlassesMode = async (target: "2d" | "3d") => {
    setSwitchingGlasses(true);
    const result = await setGlassesMode(target);
    if (!mounted.current) return;
    setSwitchingGlasses(false);
    if (result.ok) {
      setGlassesStatus(result.data);
    } else {
      setErrors((current) => [...current, result.error]);
    }
    await refresh(true);
  };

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

  /** Persists live depth / 3D controls (`control set <appid> ...`) and reloads rows. */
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

  /** Runs Stereo Comfort X-Ray on the latest Steam screenshot for `appid`. */
  const runXray = async (appid: number) => {
    setXrayByApp((current) => ({
      ...current,
      [appid]: {
        loading: true,
        report: current[appid]?.report ?? null,
        error: null,
      },
    }));
    const result = await xray(appid);
    if (!mounted.current) return;
    if (result.ok) {
      setXrayByApp((current) => ({
        ...current,
        [appid]: { loading: false, report: result.data, error: null },
      }));
    } else {
      setXrayByApp((current) => ({
        ...current,
        [appid]: {
          loading: false,
          report: null,
          error: formatXrayError(result.error),
        },
      }));
    }
  };

  /** Applies the X-Ray recommended depth locally right away and persists it via `control set`. */
  const applySafeDepth = async (row: GameRow, recommendedDepth: number) => {
    setGames((current) =>
      current
        ? current.map((g) =>
            g.appid === row.appid ? { ...g, depth: recommendedDepth } : g,
          )
        : current,
    );
    await runControl(row, recommendedDepth);
  };

  const runningAppId = currentRunningAppId();

  return (
    <PanelSection>
      {glassesStatus ? (
        <>
          <Field
            label={GLASSES_LABELS[glassesStatus.glasses]}
            description={glassesStatus.message}
          />
          {glassesStatus.glasses !== "not-connected" && (
            <PanelSectionRow>
              <ButtonItem
                layout="below"
                disabled={switchingGlasses}
                onClick={() =>
                  void toggleGlassesMode(
                    glassesStatus.glasses === "3d" ? "2d" : "3d",
                  )
                }
              >
                {switchingGlasses
                  ? "Switching Glasses…"
                  : glassesStatus.glasses === "3d"
                    ? "Switch Glasses to 2D"
                    : "Switch Glasses to 3D"}
              </ButtonItem>
            </PanelSectionRow>
          )}
        </>
      ) : (
        <Field label="Dimensions" description="Loading…" />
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
        (games ?? []).map((row) => {
          const xrayState = xrayByApp[row.appid];
          const report = xrayState?.report ?? null;
          const verdictMeta = report ? VERDICT_META[report.verdict] : null;
          const recommendedDepth = report?.recommended_depth ?? null;
          const isRunning = runningAppId === row.appid;
          const unifiedChecked =
            isRunning && row.switch_on ? row.stereo_3d : row.switch_on;

          return (
            <div key={row.appid}>
              <PanelSectionRow>
                <ToggleField
                  label={row.name}
                  description={row.flat_reason ?? row.status_label}
                  checked={unifiedChecked}
                  onChange={(on) =>
                    void (isRunning && row.switch_on
                      ? runControl(row, undefined, on, true)
                      : runSwitch(row, on))
                  }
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
              {row.switch_on && (
                <>
                  <PanelSectionRow>
                    <ButtonItem
                      layout="below"
                      disabled={xrayState?.loading ?? false}
                      onClick={() => void runXray(row.appid)}
                    >
                      {xrayState?.loading
                        ? "Checking 3D Comfort…"
                        : "Check 3D Comfort (X-Ray)"}
                    </ButtonItem>
                  </PanelSectionRow>
                  {xrayState?.error && (
                    <PanelSectionRow>
                      <Field label="Stereo X-Ray" description={xrayState.error} />
                    </PanelSectionRow>
                  )}
                  {report && verdictMeta && (
                    <PanelSectionRow>
                      <Field
                        label={
                          <span style={{ color: verdictMeta.color }}>
                            {`Stereo X-Ray: ${verdictMeta.label}`}
                          </span>
                        }
                        description={`${report.max_far_px.toFixed(1)}px / ${report.ceiling_px.toFixed(1)}px · ${report.hud_aligned ? "HUD ok" : "HUD floating"}`}
                      />
                    </PanelSectionRow>
                  )}
                  {recommendedDepth !== null && recommendedDepth !== row.depth && (
                    <PanelSectionRow>
                      <ButtonItem
                        layout="below"
                        onClick={() => void applySafeDepth(row, recommendedDepth)}
                      >
                        {`Apply Safe Depth (${recommendedDepth})`}
                      </ButtonItem>
                    </PanelSectionRow>
                  )}
                </>
              )}
            </div>
          );
        })
      )}
    </PanelSection>
  );
}
