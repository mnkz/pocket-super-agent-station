import { invoke } from "@tauri-apps/api/core";
import { createResource } from "./resource";

export type CacheMode = "isolated" | "shared" | "off";
export type Family = "node" | "python" | "models" | "xdg" | "tmp";
export const FAMILIES: readonly Family[] = ["node", "python", "models", "xdg", "tmp"];
export const MODES: readonly CacheMode[] = ["isolated", "shared", "off"];

export type Modes = Record<Family, CacheMode>;

/** Préréglage d'autonomie des agents d'un projet. */
export type Autonomy = "cautious" | "balanced" | "autonomous";
export const AUTONOMIES: readonly Autonomy[] = ["cautious", "balanced", "autonomous"];

export interface StationSettings {
  isolation: boolean;
  modes: Modes;
  maxAgents: number;
  basePort: number | null;
  /** Budget en dollars par agent, `null` : aucun. */
  agentBudgetUsd: number | null;
  /** Budget en dollars par jour pour le projet, `null` : aucun. */
  dayBudgetUsd: number | null;
  budgetMode: "warn" | "stop";
  autonomy: Autonomy;
  /** Accepte seul l'écran de confiance des CLI dans les worktrees. */
  trustRepo: boolean;
  /** « Spec d'abord » : spec validée avant le code pour les demandes moyennes ou grosses. */
  specFirst: boolean;
  /** Choix explicite « Qualité visuelle », `null` : défaut du type de projet. */
  visualQuality: boolean | null;
}

export interface StationPatch {
  autonomy?: Autonomy;
  isolation?: boolean;
  modes?: Partial<Modes>;
  maxAgents?: number;
  /** Un montant nul ou négatif retire le budget. */
  agentBudgetUsd?: number;
  dayBudgetUsd?: number;
  budgetMode?: "warn" | "stop";
  trustRepo?: boolean;
  specFirst?: boolean;
}

export interface EnvVar {
  name: string;
  value: string;
  /** Code de raison, traduit par l'interface. */
  reason: string;
}

/** Nombre de ports du bloc d'un projet. */
export const PORT_BLOCK = 20;
export const MAX_AGENTS_CAP = 4;

/** Réglages de station, par identifiant de projet. */
export const stationRes = createResource<number, StationSettings>((projectId) =>
  invoke<StationSettings>("get_project_settings", { projectId }),
);

/** Variables injectées ; clé « projet:agent » (agent = « - » pour le terminal du projet). */
export const stationEnvRes = createResource<string, EnvVar[]>((key) => {
  const [p, a] = key.split(":");
  return invoke<EnvVar[]>("get_station_env", {
    projectId: Number(p),
    agentId: a === "-" ? null : Number(a),
  });
});

const usedKeys = new Set<string>();

export const envKey = (projectId: number, agentId: number | null): string => {
  const key = `${projectId}:${agentId === null ? "-" : agentId}`;
  usedKeys.add(key);
  return key;
};

/** Enregistre un patch, puis rafraîchit les variables affichées. */
export async function updateStation(projectId: number, patch: StationPatch): Promise<StationSettings> {
  const next = await invoke<StationSettings>("update_project_settings", { projectId, patch });
  stationRes.set(projectId, next);
  const prefix = `${projectId}:`;
  await Promise.all(
    [...usedKeys]
      .filter((k) => k.startsWith(prefix))
      .map((k) => stationEnvRes.reload(k)),
  );
  return next;
}

/** « Qualité visuelle » effective du projet (choix explicite, sinon défaut du type). */
export const visualQualityRes = createResource<number, boolean>((projectId) =>
  invoke<boolean>("visual_quality_get", { projectId }),
);

export async function setVisualQuality(projectId: number, on: boolean): Promise<void> {
  const v = await invoke<boolean>("visual_quality_set", { projectId, on });
  visualQualityRes.set(projectId, v);
  await stationRes.reload(projectId);
}

/** Preset du catalogue (cachés exclus). `name` et `description` : clé i18n si elle commence par `preset.`. */
export interface Preset {
  id: string;
  name: string;
  description: string;
  default: boolean;
  cli: string | null;
  model: string | null;
  skills: string[];
}

/** Catalogue affiché dans le menu ; clé fixe (`0`). */
export const presetsRes = createResource<number, Preset[]>(() => invoke<Preset[]>("presets_list"));

/** Dernier preset choisi du projet (le défaut sans choix). */
export const presetChoiceRes = createResource<number, string>((projectId) =>
  invoke<string>("preset_get", { projectId }),
);

export async function setPreset(projectId: number, id: string): Promise<void> {
  const v = await invoke<string>("preset_set", { projectId, id });
  presetChoiceRes.set(projectId, v);
}

/** Station telle que renvoyée par le cœur (champs utiles à la modale). */
export interface StationRow {
  id: number;
  projectId: number;
  presetId: string;
  presetToml: string;
  name: string | null;
  budgetUsd: number | null;
}

/** Réglages de la modale « Nouvelle station ». */
export interface StationInput {
  name: string;
  presetId: string;
  cli: string | null;
  model: string | null;
  skills: string[];
  budgetUsd: number | null;
}

export const stationGet = (id: number) => invoke<StationRow>("station_get", { id });
export const stationCreate = (projectId: number, input: StationInput) =>
  invoke<StationRow>("station_create", { projectId, input });
export const stationUpdate = (id: number, input: StationInput) =>
  invoke<StationRow>("station_update", { id, input });
