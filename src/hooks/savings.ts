import { invoke } from "@tauri-apps/api/core";
import { trackedResource } from "./usage";

export type SavingsRange = "today" | "7d" | "30d";

export type SavingsEstimate = "ok" | "noLevers" | "notEnoughData";

export interface DaySavings {
  /** `YYYY-MM-DD`, jour local. */
  day: string;
  costUsd: number;
  avoidedUsd: number;
}

export interface LeverSavings {
  id: "lean" | "effort" | "routing" | "compact";
  active: boolean;
  /** Part du coût de la CLI brute évitée au banc ; `null` : non mesuré. */
  benchGainPct: number | null;
  avoidedUsd: number | null;
}

export interface GroupSavings {
  id: number | null;
  name: string | null;
  costUsd: number;
  avoidedUsd: number;
}

export interface SavingsSummary {
  range: SavingsRange;
  days: number;
  quotaPercent: number | null;
  quotaCli: string | null;
  costUsd: number;
  costPartial: boolean;
  estimate: SavingsEstimate;
  rawCostUsd: number | null;
  avoidedUsd: number | null;
  avoidedPct: number | null;
  coveredCostUsd: number;
  daily: DaySavings[];
  levers: LeverSavings[];
  byAgent: GroupSavings[];
  byProject: GroupSavings[];
}

/** Rechargé à chaque `usage-changed`, comme les autres données de consommation. */
export const savingsRes = trackedResource<SavingsRange, SavingsSummary>((range) =>
  invoke<SavingsSummary>("savings_summary", { range, tzOffsetMinutes: -new Date().getTimezoneOffset() }),
);
