import { invoke } from "@tauri-apps/api/core";
import { createResource } from "./resource";

/** Groupe Best-of-N : la même tâche lancée sur plusieurs CLI. */
export interface BestOfGroup {
  id: number;
  projectId: number;
  task: string;
  testCommand: string | null;
  createdAt: number;
  /** Agent gardé ; `null` tant que rien n'a été choisi. */
  pickedAgentId: number | null;
  /** Candidats restants. */
  candidates: number;
}

export type TestStatus = "running" | "pass" | "fail" | "timeout";

export interface TestResult {
  status: TestStatus;
  exitCode: number | null;
  durationMs: number;
  /** Fin de la sortie de la commande de test. */
  output: string;
}

export type CandidateState = "running" | "done" | "failed" | "idle" | "nochange";

export interface Candidate {
  agentId: number;
  name: string;
  cliId: string | null;
  branch: string;
  model: string | null;
  /** Vrai : modèle demandé, pas encore vu en consommation. */
  modelPlanned: boolean;
  state: CandidateState;
  durationSecs: number | null;
  filesChanged: number;
  insertions: number;
  deletions: number;
  /** `null` : aucune consommation connue. */
  tokens: number | null;
  costUsd: number | null;
  costPartial: boolean;
  tests: TestResult | null;
  picked: boolean;
}

export interface Comparison {
  group: Omit<BestOfGroup, "candidates">;
  candidates: Candidate[];
  /** Meilleur candidat (tests OK puis moins de tokens), connu quand tous ont fini. */
  bestAgentId: number | null;
}

export interface PickOutcome {
  mergedBranch: string;
  baseBranch: string;
  removed: number[];
  failures: string[];
}

export type BestOfTier = "light" | "standard" | "heavy";

export interface BestOfStart {
  projectId: number;
  task: string;
  clis: string[];
  tier: BestOfTier | null;
  testCommand: string | null;
}

export const bestofGroupsRes = createResource<number, BestOfGroup[]>((projectId) =>
  invoke<BestOfGroup[]>("bestof_list", { projectId }),
);

export const bestofCompareRes = createResource<number, Comparison>((groupId) =>
  invoke<Comparison>("bestof_compare", { groupId }),
);

export const bestofStart = (args: BestOfStart): Promise<BestOfGroup> =>
  invoke<BestOfGroup>("bestof_start", { ...args });

export const bestofPick = (groupId: number, agentId: number, allowSecrets = false): Promise<PickOutcome> =>
  invoke<PickOutcome>("bestof_pick", { groupId, agentId, allowSecrets });
