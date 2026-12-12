import { invoke } from "@tauri-apps/api/core";
import { createResource } from "./resource";

export const RULE_FILES = ["AGENTS.md", "CLAUDE.md", "GEMINI.md"] as const;
export type RuleFile = (typeof RULE_FILES)[number];

export interface RulesInfo {
  text: string;
  path: string;
  /** Estimation (caractères / 4). */
  estimatedTokens: number;
  /** Fichiers du dépôt qui contiennent déjà le bloc. */
  synced: string[];
}

export interface FileDiff {
  file: string;
  created: boolean;
  changed: boolean;
  line: number;
  removed: string[];
  added: string[];
}

export type LessonStatus = "pending" | "accepted" | "rejected";

export interface Lesson {
  id: number;
  projectId: number;
  agentId: number | null;
  agentName: string | null;
  text: string;
  reason: string | null;
  status: LessonStatus;
  /** Millisecondes depuis l'epoch. */
  createdAt: number;
}

export const rulesRes = createResource<number, RulesInfo>((projectId) =>
  invoke<RulesInfo>("rules_get", { projectId }),
);

export const lessonsRes = createResource<number, Lesson[]>((projectId) =>
  invoke<Lesson[]>("list_lessons", { projectId }),
);
