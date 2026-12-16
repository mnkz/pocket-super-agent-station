import { invoke } from "@tauri-apps/api/core";
import { createResource } from "./resource";
import type { Role } from "./profiles";

export type ChatRole = "user" | "orchestrator" | "event";
export type ChatKind = "" | "ask" | "started" | "done" | "failed" | "stopped" | "budget" | "lesson" | "review" | "trust" | "auto" | "separator";

export interface ChatMeta {
  name?: string | null;
  text?: string;
  lessonId?: number;
  /** Revue : CLI du relecteur, nombre de remarques, sens (envoyées à l'agent ou reçues d'un relecteur). */
  reviewer?: string;
  count?: number;
  direction?: "sent" | "received" | "cancelled";
  /** Relecture annulée : auteur, raison (`failed|stopped|noChanges|error`) et détail. */
  author?: string;
  reason?: "failed" | "stopped" | "noChanges" | "error";
  detail?: string;
  profile?: string;
  code?: number | null;
  spentUsd?: number;
  limitUsd?: number;
  scope?: "agent" | "day";
  /** Écran de confiance : accepté par le réglage du projet (sinon par l'utilisateur). */
  auto?: boolean;
  /** Demande d'un agent : réponses courtes proposées. */
  options?: string[];
  /** Demande : décision récurrente (git.push…), propose « Oui, toujours ». */
  key?: string;
  /** Message : fichier à ouvrir (le chemin est revalidé côté Rust au clic). */
  open?: string;
  /** Message de l'orchestrateur : bilan de fin de demande (carte « Demande terminée »). */
  final?: boolean;
  /** Message de l'utilisateur : chemins des images jointes. */
  images?: string[];
  /** Message d'un agent qui n'est pas l'orchestrateur : son nom et son rôle. */
  from?: string;
  fromRole?: Role;
  diff?: { filesChanged: number; insertions: number; deletions: number } | null;
}

export interface ChatMessage {
  id: number;
  projectId: number;
  role: ChatRole;
  text: string;
  agentId: number | null;
  /** Millisecondes depuis l'epoch. */
  createdAt: number;
  kind: ChatKind;
  meta: ChatMeta | null;
}

export type OrchestratorState = "none" | "running" | "waiting";

export interface OrchestratorStatus {
  agentId: number | null;
  sessionId: number | null;
  state: OrchestratorState;
  /** Agents du projet (hors orchestrateur) dont la session est ouverte. */
  workersRunning: number;
}

export interface ThreadOrchestrator {
  id: number;
  name: string;
  state: "running" | "waiting" | "ended";
}

/** Fil d'un orchestrateur : l'orchestrateur affiché et ses messages (filtrés en Rust). */
export interface ChatThread {
  orchestrator: ThreadOrchestrator | null;
  messages: ChatMessage[];
}

/** Conversation entière d'un projet (cartes de décision, bilan), rechargée à `chat-changed`. */
export const chatRes = createResource<number, ChatMessage[]>((projectId) =>
  invoke<ChatMessage[]>("list_chat", { projectId }),
);

/** Clé d'un fil : `projet:agent` (agent du graphe ou du terminal choisi, vide = orchestrateur en cours). */
export function threadKey(projectId: number, focusAgentId: number | null): string {
  return `${projectId}:${focusAgentId ?? ""}`;
}

/** Fil du chat, rechargé à chaque événement `chat-changed`. */
export const threadRes = createResource<string, ChatThread>((key) => {
  const [projectId, focus] = key.split(":");
  return invoke<ChatThread>("chat_thread", {
    projectId: Number(projectId),
    focusAgentId: focus === "" ? null : Number(focus),
  });
});

/** Orchestrateur en cours du projet (état dérivé des sessions). */
export const orchestratorRes = createResource<number, OrchestratorStatus>((projectId) =>
  invoke<OrchestratorStatus>("chat_status", { projectId }),
);

/** Libellé traduit d'une décision « toujours » connue ; les autres clés s'affichent telles quelles. */
export const RULE_LABELS = {
  "git.push": "chat.rules.gitPush",
  "git.commit": "chat.rules.gitCommit",
  merge: "chat.rules.merge",
} as const;

export function knownRule(key: string): key is keyof typeof RULE_LABELS {
  return key in RULE_LABELS;
}
