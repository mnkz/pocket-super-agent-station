import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { createResource, type Resource } from "./resource";

export interface Totals {
  input: number;
  output: number;
  cacheRead: number;
  cacheWrite: number;
  costUsd: number;
  /** Des tokens de modèles sans prix connu ne sont pas chiffrés. */
  costPartial: boolean;
}

export interface ModelUsage extends Totals {
  cliId: string;
  model: string;
}

export interface UsageSummary extends Totals {
  sessions: number;
  byModel: ModelUsage[];
}

export interface AgentUsage extends Totals {
  agentId: number | null;
  name: string | null;
  sessions: number;
}

export interface SessionUsage extends Totals {
  cliId: string;
  sessionId: string;
  cwd: string;
  agentId: number | null;
  projectId: number | null;
  /** Millisecondes depuis l'epoch. */
  startedAt: number;
  endedAt: number;
  models: string[];
}

export interface QuotaWindow {
  label: string;
  windowMinutes: number;
  usedPercent: number;
  /** Secondes depuis l'epoch. */
  resetsAt: number | null;
  used: number | null;
  limit: number | null;
}

export interface QuotaStatus {
  cliId: string;
  source: "cli" | "budget" | "none";
  supported: boolean;
  stale: boolean;
  windows: QuotaWindow[];
}

export type Period = "today" | "week" | "month";

/** Une période d'une CLI : totaux (tokens, coût estimé) et nombre de sessions. */
export interface CliPeriod extends Totals {
  sessions: number;
}

/** Ligne de la vue « Toutes les CLI » (`usage_by_cli`). */
export interface CliRow {
  cliId: string;
  /** Faux : aucune lecture des journaux de cette CLI. */
  tracked: boolean;
  /** Code de la raison quand la CLI n'est pas suivie. */
  reason: string | null;
  today: CliPeriod;
  week: CliPeriod;
  month: CliPeriod;
  avgCostUsd: number | null;
  cacheShare: number | null;
  quota: QuotaWindow[];
  quotaStale: boolean;
}

/** Base du coût moyen par session et de la part du cache. */
export type CliRange = "today" | "7d" | "30d";

export const totalTokens = (t: Totals): number => t.input + t.output + t.cacheRead + t.cacheWrite;

export function sumTotals(items: readonly Totals[]): Totals {
  const acc: Totals = { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, costUsd: 0, costPartial: false };
  for (const t of items) {
    acc.input += t.input;
    acc.output += t.output;
    acc.cacheRead += t.cacheRead;
    acc.cacheWrite += t.cacheWrite;
    acc.costUsd += t.costUsd;
    acc.costPartial = acc.costPartial || t.costPartial;
  }
  return acc;
}

export function periodSince(period: Period, now: number = Date.now()): number {
  if (period === "today") {
    const d = new Date(now);
    d.setHours(0, 0, 0, 0);
    return d.getTime();
  }
  return now - (period === "week" ? 7 : 30) * 86_400_000;
}

/** Ressources rechargées à chaque `usage-changed` : on retient les clés déjà demandées. */
const tracked: { reload: (key: never) => Promise<void>; keys: Set<string | number> }[] = [];

export function trackedResource<K extends string | number, T>(
  fetcher: (key: K) => Promise<T>,
): Resource<K, T> {
  const keys = new Set<K>();
  const res = createResource<K, T>((key) => {
    keys.add(key);
    return fetcher(key);
  });
  tracked.push({ reload: res.reload as (key: never) => Promise<void>, keys });
  return res;
}

/** Totaux par agent d'un projet (tout l'historique). */
export const byAgentRes = trackedResource<number, AgentUsage[]>((projectId) =>
  invoke<AgentUsage[]>("usage_by_agent", { projectId }),
);

/** Clé `projet|période`. */
export const periodKey = (projectId: number | "all", period: Period): string => `${projectId}|${period}`;
function parseKey(key: string): { projectId: number | null; since: number } {
  const [id = "0", period = "today"] = key.split("|");
  return { projectId: id === "all" ? null : Number(id), since: periodSince(period as Period) };
}

export const summaryRes = trackedResource<string, UsageSummary>((key) => {
  const { projectId, since } = parseKey(key);
  return invoke<UsageSummary>("usage_summary", { filter: { projectId, since } });
});

export const usageSessionsRes = trackedResource<string, SessionUsage[]>((key) => {
  const { projectId, since } = parseKey(key);
  return invoke<SessionUsage[]>("usage_sessions", { filter: { projectId, since } });
});

export const quotaRes = trackedResource<"all", QuotaStatus[]>(() => invoke<QuotaStatus[]>("quota_status"));

let listening = false;
export function listenUsage(): void {
  if (listening) return;
  listening = true;
  void listen("usage-changed", () => {
    for (const t of tracked) for (const k of t.keys) void t.reload(k as never);
  });
}

/** Toutes les CLI côte à côte, rechargé à chaque `usage-changed`. */
export const cliCompareRes = trackedResource<CliRange, CliRow[]>((range) =>
  invoke<CliRow[]>("usage_by_cli", { range, tzOffsetMinutes: -new Date().getTimezoneOffset() }),
);
