import { invoke } from "@tauri-apps/api/core";
import { createResource } from "./resource";

export interface NightPlan {
  projectId: number;
  cli: string;
  budgetUsd: number | null;
  budgetTokens: number | null;
  /** Minutes depuis minuit (heure locale). */
  endMin: number;
  fixedMin: number | null;
  state: "scheduled" | "running";
  /** ms depuis l'epoch. */
  triggerAt: number;
  triggerSource: "quota" | "fixed";
  endAt: number;
  startedAt: number | null;
  taskIds: number[];
}

export interface NightInfo {
  plan: NightPlan | null;
  /** Reset de quota connu par CLI (ms). */
  resets: Record<string, number>;
  clockOffset: number;
}

export interface NightPlanInput {
  cli: string;
  budgetUsd: number | null;
  budgetTokens: number | null;
  endMin: number;
  fixedMin: number | null;
  taskIds: number[];
}

export type NightOutcome = "done" | "failed" | "stopped" | "not_started";

export interface NightReportTask {
  extId: string;
  title: string;
  outcome: NightOutcome;
  agent: string | null;
  branch: string | null;
  files: number;
  insertions: number;
  deletions: number;
  costUsd: number;
  tokens: number;
}

export interface NightReportAlert {
  kind: "secrets" | "waste" | "budget" | "end_time" | "unlaunched";
  subject: string;
  value: number;
}

export interface NightReport {
  projectId: number;
  projectName: string;
  cli: string;
  startedAt: number | null;
  finishedAt: number;
  durationMs: number;
  stop: "done" | "budget" | "end_time" | "cancelled" | "missed";
  budgetUsd: number | null;
  budgetTokens: number | null;
  spentUsd: number;
  tokens: number;
  done: number;
  failed: number;
  notStarted: number;
  tasks: NightReportTask[];
  alerts: NightReportAlert[];
}

export interface StoredNightReport {
  id: number;
  createdAt: number;
  seen: boolean;
  report: NightReport;
}

export const nightRes = createResource<number, NightInfo>((projectId) =>
  invoke<NightInfo>("night_info", { projectId }),
);

export const nightReportsRes = createResource<"unseen", StoredNightReport[]>(() =>
  invoke<StoredNightReport[]>("night_reports"),
);

/** Minutes depuis minuit <-> « HH:MM » d'un champ `time`. */
export function minToTime(min: number): string {
  const h = Math.floor(min / 60);
  const m = min % 60;
  return `${String(h).padStart(2, "0")}:${String(m).padStart(2, "0")}`;
}

export function timeToMin(v: string): number | null {
  const m = /^(\d{1,2}):(\d{2})$/.exec(v);
  if (m === null) return null;
  const min = Number(m[1]) * 60 + Number(m[2]);
  return min < 1440 ? min : null;
}
