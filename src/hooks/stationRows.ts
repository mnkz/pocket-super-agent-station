import { invoke } from "@tauri-apps/api/core";
import { createResource } from "./resource";

/** Station d'un projet, avec ses agents et son coût (commande `stations_list`). */
export interface StationRow {
  id: number;
  projectId: number;
  presetId: string;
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
