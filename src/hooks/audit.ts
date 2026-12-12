import { invoke } from "@tauri-apps/api/core";
import { createResource } from "./resource";

export type Risk = "low" | "medium" | "high";

export interface AuditReason {
  /** Code traduit par l'interface (`audit.reasons.<code>`). */
  code: string;
  level: Risk;
  /** Noms de fichiers, d'outils ou d'hôtes : jamais une valeur de config. */
  detail: string;
}

export interface AuditItem {
  kind: "skill" | "mcp";
  name: string;
  source: string;
  risk: Risk;
  reasons: AuditReason[];
  command: string | null;
  envKeys: string[];
  headerKeys: string[];
  allowedTools: string[];
}

export interface AuditReport {
  skills: AuditItem[];
  mcp: AuditItem[];
}

/** Clé « projet » ou « - » (sans projet). */
export const auditRes = createResource<string, AuditReport>((key) =>
  invoke<AuditReport>("audit_all", { projectId: key === "-" ? null : Number(key) }),
);

export const auditFolder = (path: string): Promise<AuditItem> =>
  invoke<AuditItem>("audit_folder", { path });
