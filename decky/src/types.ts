export interface StatusReport {
  glasses: string;
  message: string;
}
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
export interface LaunchText { options: string; }
export interface CollectionPlan { name: string; wanted: number[]; add: number[]; remove: number[]; }
export interface LogLines { lines: string[]; text: string; }
export interface SwitchState { appid: number; on: boolean; }
export interface DoctorCheck { name: string; ok: boolean; detail: string; fix: string; }
export interface DoctorReport { checks: DoctorCheck[]; ok: boolean; }
