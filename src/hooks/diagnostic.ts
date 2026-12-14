import { invoke } from "@tauri-apps/api/core";
import { save } from "@tauri-apps/plugin-dialog";

export type DiagnosticScope = "all" | "last_request";

/** Rapport de diagnostic en Markdown, construit et anonymisé côté Rust. */
export const fetchDiagnostic = (projectId: number | null, scope: DiagnosticScope): Promise<string> =>
  invoke<string>("diagnostic_report", { projectId, scope });

/** Génère puis copie le rapport dans le presse-papiers. */
export async function copyDiagnostic(projectId: number | null, scope: DiagnosticScope): Promise<void> {
  await navigator.clipboard.writeText(await fetchDiagnostic(projectId, scope));
}

/** Demande un fichier `.md` à l'utilisateur puis y écrit `text` ; `false` si annulé. */
export async function saveDiagnostic(text: string, defaultName: string, fileType: string): Promise<boolean> {
  const path = await save({ defaultPath: defaultName, filters: [{ name: fileType, extensions: ["md"] }] });
  if (path === null) return false;
  await invoke<void>("diagnostic_save", { path, text });
  return true;
}
