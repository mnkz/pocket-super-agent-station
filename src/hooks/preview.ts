import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { createResource } from "./resource";

/** Serveur de dev détecté sur un agent. */
export interface Preview {
  agentId: number;
  projectId: number;
  port: number;
  url: string;
  /** `ports` : bloc de ports de l'agent ; `output` : URL vue dans sa sortie. */
  source: "ports" | "output";
}

/** Serveurs de dev détectés, tous projets confondus (sonde toutes les 5 s côté Rust). */
export const previewsRes = createResource<"all", Preview[]>(() => invoke<Preview[]>("list_previews", { projectId: null }));

let listening = false;
export function listenPreviews(): void {
  if (listening) return;
  listening = true;
  void listen("previews-changed", () => void previewsRes.reload("all"));
}

/** Premier aperçu de chaque agent. */
export function firstByAgent(list: Preview[]): Map<number, Preview> {
  const m = new Map<number, Preview>();
  for (const p of list) if (!m.has(p.agentId)) m.set(p.agentId, p);
  return m;
}
