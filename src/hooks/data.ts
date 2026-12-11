import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { createResource } from "./resource";

export interface Project {
  id: number;
  name: string;
  path: string;
  addedAt: number;
}

export interface Agent {
  id: number;
  projectId: number;
  name: string;
  cliId: string | null;
  branch: string;
  baseBranch: string;
  worktreePath: string;
  createdAt: number;
}

export type AuthState = "connected" | "disconnected" | "unknown";

export interface CliInfo {
  id: string;
  name: string;
  installed: boolean;
  path: string | null;
  version: string | null;
  auth: AuthState;
}

export interface SessionInfo {
  sessionId: number;
  projectId: number;
  agentId: number | null;
  cliId: string | null;
  status: "running" | "exited";
  exitCode: number | null;
  startedAt: number;
}

/** Liste des projets (clé unique). */
export const projectsRes = createResource<"all", Project[]>(() => invoke<Project[]>("list_projects"));

/** Agents d'un projet, par identifiant de projet. */
export const agentsRes = createResource<number, Agent[]>((projectId) =>
  invoke<Agent[]>("list_agents", { projectId }),
);

/** CLI détectées : le cache Rust au premier appel, une vraie détection au rechargement. */
export const clisRes = createResource<"all", CliInfo[]>((_k, force) =>
  invoke<CliInfo[]>("detect_clis", { refresh: force }),
);

/** Sessions de terminal, rechargées à chaque événement `sessions-changed`. */
export const sessionsRes = createResource<"all", SessionInfo[]>(() =>
  invoke<SessionInfo[]>("list_sessions"),
);

let sessionsListening = false;
export function listenSessions(): void {
  if (sessionsListening) return;
  sessionsListening = true;
  void listen("sessions-changed", () => {
    void sessionsRes.reload("all");
  });
}
