import { invoke } from "@tauri-apps/api/core";
import { createResource } from "./resource";

export type TaskStatus = "todo" | "running" | "done" | "failed" | "blocked";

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
