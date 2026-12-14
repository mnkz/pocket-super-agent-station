import { invoke } from "@tauri-apps/api/core";
import { createResource } from "./resource";

export type TaskStatus = "todo" | "running" | "done" | "failed" | "blocked" | "stopped";

export interface TaskItem {
  id: number;
  projectId: number;
  extId: string;
  title: string;
  detail: string;
  deps: string[];
  status: TaskStatus;
  agentId: number | null;
  tier: "light" | "standard" | "heavy" | null;
  /** Niveau topologique (0 = sans dépendance). */
  level: number;
  /** Nom de l'agent qui a fait la tâche, gardé après son retrait. */
  agentName: string | null;
  /** Coût de l'agent de la tâche (USD), 0 si inconnu. */
  costUsd: number;
  /** Durée en secondes (lancement jusqu'à la fin ou maintenant), null si jamais lancée. */
  durationSecs: number | null;
}

export interface TaskGraph {
  tasks: TaskItem[];
  auto: boolean;
}

export interface LaunchReport {
  launched: string[];
  limitReached: boolean;
  errors: string[];
}

export const taskGraphRes = createResource<number, TaskGraph>((projectId) =>
  invoke<TaskGraph>("taskgraph_list", { projectId }),
);
