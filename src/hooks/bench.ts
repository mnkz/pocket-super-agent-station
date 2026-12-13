import { useSyncExternalStore } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { createResource } from "./resource";

export interface BenchTaskInfo {
  id: string;
  title: { fr: string; en: string };
  kind: string;
  /** Classe d'agent : mechanical, dev, question, review ou tests. */
  class: string;
  /** `mini` (petits dépôts), `shop` (dépôt réaliste), `ponytail` ou `swebench` (suites externes). */
  suite: string;
  estTokens: number;
}

export interface BenchVariantDef {
  id: string;
  levers: string[];
  /** Variante « modèle fixe » : niveau dont le modèle est forcé. */
  tier: "light" | "standard" | "heavy" | null;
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
  /** Modèle réellement utilisé, vide si inconnu. */
  model: string;
  /** Lignes de code source ajoutées (diff git hors tests), suites externes. */
  srcLoc: number | null;
  createdAt: number;
}

export interface BenchStats {
  n: number;
  tokensMean: number;
  tokensStd: number;
  /** Tokens neufs (entrée non cachée + sortie), cache lu, cache écrit (moyennes). */
  freshMean: number;
  cacheReadMean: number;
  cacheWriteMean: number;
  durationMeanMs: number;
  successes: number;
  successRate: number;
  costMean: number | null;
  models: string[];
}

export interface BenchGroup {
  taskId: string;
  cliId: string;
  variants: Record<string, BenchStats | undefined>;
  /** Variation signée des tokens par rapport à la baseline, en % (moins = moins de tokens). */
  variations: Record<string, number | undefined>;
  /** Variation signée du coût par rapport à la baseline, en %. */
  costVariations: Record<string, number | undefined>;
}

export interface BenchVariantSummary {
  tokens: number;
  baselineTokens: number;
  fresh: number;
  baselineFresh: number;
  cacheRead: number;
  baselineCacheRead: number;
  cacheWrite: number;
  baselineCacheWrite: number;
  variationPct: number | null;
  cost: number | null;
  baselineCost: number | null;
  costVariationPct: number | null;
  durationMs: number;
  baselineDurationMs: number;
  successRate: number | null;
}

export interface BenchSummary {
  runs: number;
  successBaseline: number | null;
  byVariant: Record<string, BenchVariantSummary | undefined>;
}

export interface MatrixColumn {
  /** Variante « modèle fixe » (`model-light`, …). */
  variant: string;
  tier: "light" | "standard" | "heavy";
  /** Modèle réellement utilisé. */
  model: string;
  /** Valeur passée à `--model`. */
  alias: string | null;
}

export interface MatrixCell {
  n: number;
  successes: number;
  successRate: number;
  costMean: number | null;
  costPerSuccess: number | null;
  tokensMean: number;
  durationMeanMs: number;
}

export interface MatrixRow {
  /** `mechanical`, `dev`, `question`, `review` ou `tests`. */
  class: string;
  recommended: string | null;
  cells: Record<string, MatrixCell | undefined>;
}

export interface BenchMatrix {
  cliId: string;
  columns: MatrixColumn[];
  rows: MatrixRow[];
  reps: number;
  indicative: boolean;
}

export interface MatrixChange {
  kind: "profile" | "routing";
  target: string;
  class: string;
  from: string | null;
  to: string;
  profileId: number | null;
}

export interface MatrixPlan {
  cliId: string;
  changes: MatrixChange[];
  skipped: { target: string; reason: "noData" | "otherCli" }[];
}

export interface BenchRun {
  runId: number | null;
  runs: number[];
  running: number | null;
  rows: BenchRow[];
  aggregate: { groups: BenchGroup[]; summary: BenchSummary; variantOrder: string[] };
  matrices: BenchMatrix[];
}

export interface BenchEstimate {
  runs: number;
  tokens: number;
  usd: number;
  perCli: { cliId: string; runs: number; tokens: number; usd: number }[];
  /** Coût estimé par variante. */
  perVariant: Record<string, number>;
}

export interface BenchProgress {
  runId: number;
  done: number;
  total: number;
  status: "running" | "done" | "cancelled" | "capped" | "error";
  current: { taskId: string; cliId: string; variant: string; rep: number } | null;
  result: BenchRow | null;
  error: string | null;
  warning?: string | null;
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
    const kept = progress !== null && progress.runId === e.payload.runId ? (progress.warning ?? null) : null;
    setProgress({ ...e.payload, warning: e.payload.warning ?? kept });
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
