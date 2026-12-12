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

export const startDemo = (): Promise<DemoStatus> => invoke<DemoStatus>("demo_start");
export const stopDemo = (): Promise<DemoStatus> => invoke<DemoStatus>("demo_stop");
