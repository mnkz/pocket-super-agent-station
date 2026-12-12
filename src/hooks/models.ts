import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { trackedResource } from "./usage";

/** Modèle affiché sur la carte d'un agent (réel ou prévu). */
export interface AgentModel {
  agentId: number;
  /** Identifiant brut (`claude-sonnet-5-5`). */
  model: string | null;
  /** Libellé lisible (« Sonnet 5.5 »), formaté côté Rust. */
  label: string | null;
  /** Modèle demandé par le profil ou le routage, pas encore vu en consommation. */
  planned: boolean;
}

const keys = new Set<number>();
/** Modèles des agents d'un projet, rechargés à chaque `usage-changed` et `live-changed`. */
export const agentModelsRes = trackedResource<number, AgentModel[]>((projectId) => {
  keys.add(projectId);
  return invoke<AgentModel[]>("agent_models", { projectId });
});

let listening = false;
export function listenModels(): void {
  if (listening) return;
  listening = true;
  void listen("live-changed", () => {
    for (const k of keys) void agentModelsRes.reload(k);
  });
}
