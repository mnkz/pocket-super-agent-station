import { invoke } from "@tauri-apps/api/core";
import { createResource } from "./resource";

export type PairKind = "clean" | "conflict" | "unknown";

/** Deux agents qui touchent un même fichier. */
export interface PairReport {
  agentA: number;
  agentB: number;
  files: string[];
  conflicting: string[];
  kind: PairKind;
}

/** Fichiers d'un agent aussi modifiés sur la branche de base. */
export interface Divergence {
  agentId: number;
  files: string[];
}

export interface ConflictReport {
  pairs: PairReport[];
  divergences: Divergence[];
  /** Faux si git est trop ancien pour `merge-tree` : seul le chevauchement est connu. */
  mergeTree: boolean;
}

/** Rapport de conflits d'un projet, rechargé à chaque événement `conflicts-changed`. */
export const conflictsRes = createResource<number, ConflictReport>((projectId) =>
  invoke<ConflictReport>("conflicts", { projectId }),
);

/** Commentaire de diff (utilisateur ou relecteur). */
export interface DiffComment {
  id: number;
  agentId: number;
  file: string;
  line: number;
  endLine: number;
  text: string;
  status: "open" | "sent";
  /** CLI du relecteur ; vide pour l'utilisateur. */
  source: string;
  severity: "" | "blocking" | "important" | "minor";
  createdAt: number;
}
