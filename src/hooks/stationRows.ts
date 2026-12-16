import { invoke } from "@tauri-apps/api/core";
import type { TFunction } from "i18next";
import { createResource } from "./resource";
import type { Preset } from "./station";

/** Station d'un projet, avec ses agents et son coût (commande `stations_list`). */
export interface StationRow {
  id: number;
  projectId: number;
  presetId: string;
  /** Nom choisi à la création ; `null` pour les stations automatiques. */
  name: string | null;
  request: string;
  bestofGroup: number | null;
  createdAt: number;
  endedAt: number | null;
  archivedAt: number | null;
  agentIds: number[];
  costUsd: number;
}

export const stationRowsRes = createResource<number, StationRow[]>((projectId) =>
  invoke<StationRow[]>("stations_list", { projectId }),
);

export async function archiveStation(id: number, projectId: number): Promise<void> {
  await invoke("station_archive", { id });
  await stationRowsRes.reload(projectId);
}

export async function restoreStation(id: number, projectId: number): Promise<void> {
  await invoke("station_restore", { id });
  await stationRowsRes.reload(projectId);
}

/** Nom affiché d'une station : celui de son preset (clé i18n `preset.*` ou texte brut). */
export function stationName(t: TFunction, presets: Preset[] | undefined, s: StationRow): string {
  if (s.name !== null && s.name !== "") return s.name;
  const p = (presets ?? []).find((x) => x.id === s.presetId);
  if (p === undefined) return s.presetId === "legacy" ? t("sidebarStations.legacy") : s.presetId;
  return p.name.startsWith("preset.") ? t(p.name, { defaultValue: p.name }) : p.name;
}
