import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { createResource } from "./resource";

/** Coût fictif d'un agent simulé (jamais mêlé aux vraies statistiques). */
export interface DemoAgentCost {
  agentId: number;
  tokens: number;
  costUsd: number;
  model: string;
}

export interface DemoStatus {
  active: boolean;
  projectId: number | null;
  agents: DemoAgentCost[];
}

/** CLI des agents simulés (la CLI factice du banc). */
export const DEMO_CLI = "fake";

/** État du mode démo, rechargé à chaque événement `demo-changed`. */
export const demoRes = createResource<"all", DemoStatus>(() => invoke<DemoStatus>("demo_status"));

let listening = false;
export function listenDemo(): void {
  if (listening) return;
  listening = true;
  void listen("demo-changed", () => {
    void demoRes.reload("all");
  });
}

/** Oublie la position mémorisée du graphe d'un projet (l'id d'un projet démo supprimé est réutilisé). */
const forgetGraphView = (projectId: number | null | undefined): void => {
  if (projectId === null || projectId === undefined) return;
  try {
    localStorage.removeItem(`psas.graph.${projectId}`);
  } catch {
    // Stockage indisponible : rien à oublier.
  }
};

export const startDemo = async (): Promise<DemoStatus> => {
  const s = await invoke<DemoStatus>("demo_start");
  forgetGraphView(s.projectId);
  return s;
};
export const stopDemo = async (): Promise<DemoStatus> => {
  forgetGraphView(demoRes.peek("all").data?.projectId);
  return invoke<DemoStatus>("demo_stop");
};
