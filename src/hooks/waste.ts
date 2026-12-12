import { invoke } from "@tauri-apps/api/core";
import { createResource } from "./resource";

export type SignalKind = "reread" | "repeat" | "loop" | "coldCache" | "bloat" | "longNoCompact";
export type Severity = "low" | "medium" | "high";

export interface WasteSignal {
  kind: SignalKind;
  count: number;
  /** Chemin, nom d'outil ou séquence (jamais du texte de message). */
  detail: string | null;
  /** Estimation approximative. */
  wastedTokens: number;
  adviceFr: string;
  adviceEn: string;
}

export interface SessionWaste {
  cliId: string;
  sessionId: string;
  cwd: string;
  agentId: number | null;
  projectId: number | null;
  /** Millisecondes depuis l'epoch. */
  startedAt: number;
  endedAt: number;
  turns: number;
  toolCalls: number;
  totalTokens: number;
  wastedTokens: number;
  severity: Severity;
  signals: WasteSignal[];
}

export interface AgentWaste {
  agentId: number;
  wastedTokens: number;
  severity: Severity;
}

export interface KindTotal {
  kind: SignalKind;
  sessions: number;
  wastedTokens: number;
}

export interface WasteReport {
  analyzed: number;
  totalTokens: number;
  wastedTokens: number;
  sessions: SessionWaste[];
  byKind: KindTotal[];
  agents: AgentWaste[];
}

export const SIGNAL_KINDS: readonly SignalKind[] = ["reread", "repeat", "loop", "coldCache", "bloat", "longNoCompact"];

/** Rapport de gaspillage d'un projet (journaux Claude Code et Codex, 30 jours). */
export const wasteRes = createResource<number, WasteReport>((projectId) =>
  invoke<WasteReport>("waste_report", { filter: { projectId } }),
);
