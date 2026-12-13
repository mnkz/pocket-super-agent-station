import { invoke } from "@tauri-apps/api/core";
import { createResource } from "./resource";
import { reloadVault } from "./vault";

/** Portée globale (identifiant de projet 0). */
export const GLOBAL_SCOPE = 0;

export interface SecretInfo {
  name: string;
  projectId: number;
  /** Deux derniers caractères d'une longue valeur, sinon vide. */
  hint: string;
}

export type SecretKind =
  | "aws_key"
  | "github_token"
  | "slack_token"
  | "private_key"
  | "api_key"
  | "google_key"
  | "jwt"
  | "url_password"
  | "assignment"
  | "vault";

export interface SecretFinding {
  file: string;
  line: number;
  kind: SecretKind;
  name: string | null;
  /** Valeur masquée. */
  masked: string;
}

/** Secrets d'une portée (0 : globaux). Les valeurs ne reviennent jamais. */
export const secretsRes = createResource<number, SecretInfo[]>((projectId) =>
  invoke<SecretInfo[]>("secrets_list", { projectId }),
);

export const setSecret = async (projectId: number, name: string, value: string): Promise<void> => {
  await invoke("secrets_set", { projectId, name, value });
  await Promise.all([secretsRes.reload(projectId), reloadVault()]);
};

export const deleteSecret = async (projectId: number, name: string): Promise<void> => {
  await invoke("secrets_delete", { projectId, name });
  await Promise.all([secretsRes.reload(projectId), reloadVault()]);
};

export const agentSecretScan = (agentId: number): Promise<SecretFinding[]> =>
  invoke<SecretFinding[]>("agent_secret_scan", { agentId });

/** Préfixe des erreurs de fusion bloquées par le détecteur. */
export const SECRETS_BLOCK_PREFIX = "SECRETS:";
