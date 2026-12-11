import { useSyncExternalStore } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { createResource } from "./resource";

export interface BenchTaskInfo {
  id: string;
  title: { fr: string; en: string };
  kind: string;
  estTokens: number;
}

export interface BenchVariantDef {
  id: string;
  levers: string[];
}

export interface BenchTaskList {
  tasks: BenchTaskInfo[];
  variants: BenchVariantDef[];
  /** CLI factice disponible (builds debug). */
  fake: boolean;
}

export interface BenchRow {
  id: number;
  runId: number;
  taskId: string;
  cliId: string;
  variant: string;
  rep: number;
  input: number;
  output: number;
  cacheRead: number;
  cacheWrite: number;
  tokens: number;
  costUsd: number | null;
  durationMs: number;
  success: boolean;
  detail: string;
  source: string;
  error: string;
  createdAt: number;
}

export interface BenchStats {
  n: number;
  tokensMean: number;
  tokensStd: number;
  durationMeanMs: number;
  successes: number;
  successRate: number;
}

export interface BenchGroup {
  taskId: string;
  cliId: string;
  variants: Record<string, BenchStats | undefined>;
  savingsPct: number | null;
}

export interface BenchSummary {
  runs: number;
  tokensBaseline: number;
  tokensOptimized: number;
  tokensSavingsPct: number | null;
  durationBaselineMs: number;
  durationOptimizedMs: number;
  successBaseline: number | null;
  successOptimized: number | null;
}

export interface BenchRun {
  runId: number | null;
  runs: number[];
  running: number | null;
  rows: BenchRow[];
  aggregate: { groups: BenchGroup[]; summary: BenchSummary };
}

export interface BenchEstimate {
  runs: number;
  tokens: number;
  usd: number;
  perCli: { cliId: string; runs: number; tokens: number; usd: number }[];
}

export interface BenchProgress {
  runId: number;
  done: number;
  total: number;
  status: "running" | "done" | "cancelled" | "error";
  current: { taskId: string; cliId: string; variant: string; rep: number } | null;
  result: BenchRow | null;
  error: string | null;
}

export const benchTasksRes = createResource<"all", BenchTaskList>(() => invoke<BenchTaskList>("bench_list_tasks"));

/** Résultats d'un run : clé `latest` ou identifiant du run. */
export const benchRunRes = createResource<string, BenchRun>((key) =>
  invoke<BenchRun>("bench_results", { runId: key === "latest" ? null : Number(key) }),
);

let progress: BenchProgress | null = null;
const listeners = new Set<() => void>();
let listening = false;

function setProgress(p: BenchProgress | null): void {
  progress = p;
  listeners.forEach((l) => l());
}

/** Écoute `bench-progress` une fois pour toute l'app ; recharge les résultats à chaque ligne. */
export function listenBench(): void {
  if (listening) return;
  listening = true;
  void listen<BenchProgress>("bench-progress", (e) => {
    setProgress(e.payload);
    if (e.payload.result !== null || e.payload.status !== "running") {
      void benchRunRes.reload("latest");
      void benchRunRes.reload(String(e.payload.runId));
    }
  });
}

export function useBenchProgress(): BenchProgress | null {
  return useSyncExternalStore(
    (l) => {
      listeners.add(l);
      return () => {
        listeners.delete(l);
      };
    },
    () => progress,
    () => progress,
  );
}

/** Un run vient d'être lancé : l'avancement repart de zéro. */
export function resetProgress(runId: number, total: number): void {
  setProgress({ runId, done: 0, total, status: "running", current: null, result: null, error: null });
}
