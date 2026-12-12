import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { createResource } from "./resource";
import { trackedResource } from "./usage";

/** Coût en direct d'un agent (métriques OTLP, depuis le démarrage de l'app). */
export interface AgentLive {
  agentId: number;
  costUsd: number;
  tokens: number;
  /** Millisecondes depuis l'epoch. */
  updatedAt: number;
}

export type BudgetMode = "warn" | "stop";
export type BudgetSource = "otlp" | "logs";

export interface AgentBudget {
  agentId: number;
  spentUsd: number;
  source: BudgetSource;
}

export interface BudgetStatus {
  agentLimitUsd: number | null;
  dayLimitUsd: number | null;
  mode: BudgetMode;
  daySpentUsd: number;
  daySource: BudgetSource;
  agents: AgentBudget[];
}

export interface WindowPace {
  label: string;
  windowMinutes: number;
  usedPercent: number;
  /** Secondes depuis l'epoch. */
  resetsAt: number | null;
  /** Millisecondes depuis l'epoch ; `null` sans consommation récente. */
  exhaustAt: number | null;
  beforeReset: boolean;
}

export interface CliPace {
  cliId: string;
  tokensPerHour: number;
  usdPerHour: number;
  windows: WindowPace[];
}

export const liveRes = createResource<"all", AgentLive[]>(() => invoke<AgentLive[]>("live_costs"));

const budgetKeys = new Set<number>();
/** Budgets d'un projet, rechargés aussi à chaque `usage-changed`. */
export const budgetRes = trackedResource<number, BudgetStatus>((projectId) => {
  budgetKeys.add(projectId);
  return invoke<BudgetStatus>("budget_status", { projectId });
});

/** Rythme de consommation par CLI, rechargé à chaque `usage-changed`. */
export const paceRes = trackedResource<"all", CliPace[]>(() => invoke<CliPace[]>("usage_pace"));

let listening = false;
export function listenLive(): void {
  if (listening) return;
  listening = true;
  // Décalage local, pour le « jour » des budgets et l'heure des alertes.
  void invoke("set_tz_offset", { minutes: -new Date().getTimezoneOffset() }).catch(() => undefined);
  const refreshBudgets = () => {
    for (const k of budgetKeys) void budgetRes.reload(k);
  };
  void listen<AgentLive[]>("live-changed", (e) => {
    liveRes.set("all", e.payload);
    refreshBudgets();
  });
  void listen("budget-changed", refreshBudgets);
}
