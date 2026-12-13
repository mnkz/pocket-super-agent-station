import { invoke } from "@tauri-apps/api/core";
import { createResource } from "./resource";

export type SpecStage = "spec" | "plan" | "tasks" | "code" | "review" | "done";
export const SPEC_STEPS: readonly Exclude<SpecStage, "done">[] = ["spec", "plan", "tasks", "code", "review"];

/** drafting : l'orchestrateur rédige ; pending : attend ta validation ; running : en cours ; done : terminée. */
export type SpecState = "drafting" | "pending" | "running" | "done";

export interface SpecView {
  id: number;
  projectId: number;
  number: number;
  slug: string;
  title: string;
  stage: SpecStage;
  state: SpecState;
  feedback: string;
  specMd: string;
  planMd: string;
  tasksMd: string;
  branch: string | null;
  /** Dossier relatif au dépôt, ex. `specs/001-export-csv`. */
  dir: string;
  clarifications: number;
  criteria: string[];
  taskTotal: number;
  taskDone: number;
  taskFailed: number;
}

/** Dernière spec du projet, `null` s'il n'y en a aucune. */
export const specRes = createResource<number, SpecView | null>((projectId) =>
  invoke<SpecView | null>("spec_current", { projectId }),
);

export const specValidate = (id: number): Promise<void> => invoke<void>("spec_validate", { id });
export const specRequestChanges = (id: number, comment: string): Promise<void> =>
  invoke<void>("spec_request_changes", { id, comment });
export const specClose = (id: number): Promise<void> => invoke<void>("spec_close", { id });
