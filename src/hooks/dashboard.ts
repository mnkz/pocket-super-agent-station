import { invoke } from "@tauri-apps/api/core";
import { trackedResource, type QuotaStatus } from "./usage";

export type DashboardRange = "7d" | "30d";

export interface Slice {
  tokens: number;
  costUsd: number;
  costPartial: boolean;
}

export interface CliSlice extends Slice {
  cliId: string;
}

export interface DayPoint {
  /** `YYYY-MM-DD`, jour local. */
  day: string;
  tokens: number;
  costUsd: number;
  byCli: Record<string, number>;
}

export interface TopProject {
  projectId: number;
  name: string;
  tokens: number;
  costUsd: number;
  commits: number;
}

export interface Dashboard {
  days: number;
  projects: number;
  agentsTotal: number;
  agentsRunning: number;
  sessions: number;
  commits: { main: number; agents: number };
  period: Slice;
  today: Slice;
  byCli: CliSlice[];
  daily: DayPoint[];
  topProjects: TopProject[];
  /** `null` tant que l'espace disque n'a jamais été calculé. */
  diskBytes: number | null;
  quotas: QuotaStatus[];
}

/** Rechargé à chaque `usage-changed`, comme les autres données de consommation. */
export const dashboardRes = trackedResource<DashboardRange, Dashboard>((range) =>
  invoke<Dashboard>("dashboard_summary", { range, tzOffsetMinutes: -new Date().getTimezoneOffset() }),
);
