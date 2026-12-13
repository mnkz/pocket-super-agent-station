import { invoke } from "@tauri-apps/api/core";
import { createResource } from "./resource";

export type AutonomyCeiling = "cautious" | "balanced" | "autonomous";

export interface ProjectRef {
  id: number;
  name: string;
}

export interface Injection {
  name: string;
  /** 0 : secret global. */
  scope: number;
  projectId: number;
  projectName: string | null;
  agentId: number | null;
  agentName: string | null;
  cliId: string | null;
  /** Secondes depuis l'epoch. */
  at: number;
}

export interface VaultSecret {
  name: string;
  /** 0 : global. */
  projectId: number;
  projectName: string | null;
  addedAt: number;
  allowedProjects: ProjectRef[];
  lastInjection: Injection | null;
}

export interface Rules {
  allowedSecrets: string[];
  /** `null` : toutes les CLI. */
  allowedClis: string[] | null;
  webTools: boolean;
  /** `null` : tous les serveurs MCP. */
  allowedMcp: string[] | null;
  maxAutonomy: AutonomyCeiling | null;
  /** Décisions « Oui, toujours » (clés de ask_user). */
  always: string[];
}

export interface CliRule {
  id: string;
  name: string;
  webApplied: boolean;
  mcpApplied: boolean;
}

export interface RulesView {
  rules: Rules;
  globals: string[];
  clis: CliRule[];
  mcpServers: string[];
}

export interface DenialEvent {
  id: number;
  kind: string;
  projectId: number;
  agentId: number | null;
  cliId: string | null;
  detail: string;
  at: number;
}

export const vaultRes = createResource<"all", VaultSecret[]>(() => invoke<VaultSecret[]>("vault_overview"));

export const injectionsRes = createResource<"all", Injection[]>(() =>
  invoke<Injection[]>("vault_injections", { limit: 50 }),
);

export const denialsRes = createResource<"all", DenialEvent[]>(() =>
  invoke<DenialEvent[]>("vault_denials", { limit: 50 }),
);

export const rulesRes = createResource<number, RulesView>((projectId) =>
  invoke<RulesView>("vault_rules_get", { projectId }),
);

export const reloadVault = async (): Promise<void> => {
  await Promise.all([vaultRes.reload("all"), injectionsRes.reload("all"), denialsRes.reload("all")]);
};

export const saveRules = async (projectId: number, rules: Rules): Promise<void> => {
  await invoke<Rules>("vault_rules_set", { projectId, rules });
  await Promise.all([rulesRes.reload(projectId), vaultRes.reload("all")]);
};
