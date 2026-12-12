/**
 * @file Quick Access Menu (QAM) React panel for SteamOS Game Mode.
 *
 * Polls `status` (glasses connection & `3840x1080` 3D mode state) and `rows` (installed games with
 * per-game 3D switches and flat/3D explanations) every 2 seconds while the drawer is open,
 * deduplicating overlapping polls through `polling.current` and guarding post-unmount state writes
 * with `mounted.current`.
 */
import {
  ButtonItem,
  Field,
  PanelSection,
  PanelSectionRow,
  ToggleField,
} from "@decky/ui";
import { useEffect, useRef, useState, type JSX } from "react";
import {
  doctor,
  rows,
  setSwitch,
  status,
  type ApiError,
} from "./engine";
import type { DoctorReport, GameRow, StatusReport } from "./types";
import { syncCollection } from "./collection";
import { syncLaunchOptions } from "./launch";

/** Root QAM panel component rendered inside Decky's drawer. */
export function Content(): JSX.Element {
  const [glassesStatus, setGlassesStatus] = useState<StatusReport | null>(null);
  const [games, setGames] = useState<GameRow[]>([]);
  const [errors, setErrors] = useState<ApiError[]>([]);
  const [pollErrors, setPollErrors] = useState<ApiError[]>([]);
  const [report, setReport] = useState<DoctorReport | null>(null);

  const mounted = useRef(true);
  const polling = useRef<Promise<void> | null>(null);

  /** Fetches `status` and `rows` concurrently and replaces transient `pollErrors` atomically. */
  const poll = async () => {
    const [statusResult, rowsResult] = await Promise.all([status(), rows()]);
    if (!mounted.current) return;
    const nextErrors: ApiError[] = [];
    if (statusResult.ok) setGlassesStatus(statusResult.data);
    else nextErrors.push(statusResult.error);
    if (rowsResult.ok) setGames(rowsResult.data);
    else nextErrors.push(rowsResult.error);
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
    void syncCollection()
      .then((plan) =>
        "code" in plan ? [plan] : syncLaunchOptions(plan),
      )
      .catch((e): ApiError[] => [{ code: "io", message: String(e) }])
      .then((syncErrors) => {
        if (mounted.current) setErrors((current) => [...current, ...syncErrors]);
      });
    return () => {
      mounted.current = false;
      window.clearInterval(timer);
    };
  }, []);

  /** Persists a per-game 3D toggle (`switch set <appid> on|off`) and forces a fresh row reload. */
  const runSwitch = async (row: GameRow, on: boolean) => {
    const result = await setSwitch(row.appid, on);
    if (!mounted.current) return;
    if (!result.ok) setErrors((current) => [...current, result.error]);
    await refresh(true);
  };

  /** Runs `flat3d-inject doctor` and displays any failing readiness checks with their `fix`. */
  const checkSetup = async () => {
    const result = await doctor();
    if (!mounted.current) return;
    if (!result.ok) {
      setErrors((current) => [...current, result.error]);
      return;
    }
    setReport(result.data);
  };

  return (
    <PanelSection>
      {glassesStatus ? (
        <Field label={`Glasses: ${glassesStatus.glasses}`} description={glassesStatus.message} />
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
      {games.map((row) => (
        <PanelSectionRow key={row.appid}>
          <ToggleField
            label={row.name}
            description={row.flat_reason ?? row.status_label}
            checked={row.switch_on}
            onChange={(on) => void runSwitch(row, on)}
          />
        </PanelSectionRow>
      ))}
      <PanelSectionRow>
        <ButtonItem onClick={() => void checkSetup()}>Check setup</ButtonItem>
      </PanelSectionRow>
      {report?.checks
        .filter((check) => !check.ok)
        .map(({ name, detail, fix }) => (
          <Field
            key={name}
            label={name}
            description={`${detail} — ${fix}`}
          />
        ))}
    </PanelSection>
  );
}
