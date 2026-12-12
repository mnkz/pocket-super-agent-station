import { invoke } from "@tauri-apps/api/core";

/** Aperçu de la ligne de commande réelle d'un agent (aucun lancement). */
export interface LaunchPreview {
  program: string | null;
  args: string[];
  file: { name: string; content: string } | null;
  tier: string | null;
}

export const launchPreview = (agentId: number): Promise<LaunchPreview> =>
  invoke<LaunchPreview>("agent_launch_preview", { agentId });

/** Un argument long (consignes injectées) est raccourci pour l'affichage. */
export const shortArg = (a: string, max = 60): string => {
  const one = a.replace(/\s+/g, " ");
  const q = /[\s"]/.test(one) ? `"${one.length > max ? `${one.slice(0, max)}…` : one}"` : one;
  return q;
};
