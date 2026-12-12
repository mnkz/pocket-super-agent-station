import { invoke } from "@tauri-apps/api/core";

/** Un agent, actuel ou supprimé (calculé en Rust, voir `history.rs`). */
export interface HistoryEntry {
  agentId: number;
  projectId: number;
  name: string;
  role: string | null;
  cliId: string | null;
  model: string | null;
  tier: string | null;
  parentAgentId: number | null;
  reviewOf: number | null;
  origin: "manual" | "mcp" | "bestof" | "taskgraph" | "night";
  createdAt: number;
  endedAt: number | null;
  tokens: number;
  costUsd: number;
  costPartial: boolean;
  outcome: "running" | "idle" | "done" | "stopped" | "failed" | "merged";
  archived: boolean;
}

/** Terminal du projet qui n'est pas un agent (voir `terminal.rs`). */
export interface ProjectTerminal {
  sessionId: number;
  kind: "shell" | "cli";
  cliId: string | null;
  status: "running" | "exited";
  exitCode: number | null;
  startedAt: number;
  endedAt: number | null;
  port: number | null;
  lastLine: string;
}

export const fetchHistory = (projectId: number, since: number | null): Promise<HistoryEntry[]> =>
  invoke<HistoryEntry[]>("agent_history", { projectId, since });

export const fetchTerminals = (projectId: number): Promise<ProjectTerminal[]> =>
  invoke<ProjectTerminal[]>("project_terminals", { projectId });
