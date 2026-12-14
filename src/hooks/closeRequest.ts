import { invoke } from "@tauri-apps/api/core";
import type { TFunction } from "i18next";
import { agentsRes } from "./data";
import { orchestratorRes } from "./chat";
import { missionRes } from "./mission";

export interface CloseReport {
  closed: number;
  removed: number;
  kept: { name: string; reason: string; detail?: string | null }[];
}

/** « Tout clôturer » : la logique est en Rust, on rafraîchit seulement les listes. */
export async function closeRequest(projectId: number): Promise<CloseReport> {
  const report = await invoke<CloseReport>("close_request", { projectId });
  await Promise.all([agentsRes.reload(projectId), orchestratorRes.reload(projectId), missionRes.reload("all")]);
  return report;
}

/** « 6 agents clôturés · 1 gardé : app-fix (travail non fusionné) ». */
export function closeSummary(t: TFunction, r: CloseReport): string {
  const parts = [t("chat.closeRequest.removed", { count: r.removed })];
  if (r.kept.length > 0) {
    const detail = r.kept
      .map((k) => `${k.name} (${t(`chat.closeRequest.${k.reason}` as "chat.closeRequest.unmerged")}${k.detail ? ` : ${k.detail}` : ""})`)
      .join(", ");
    parts.push(`${t("chat.closeRequest.kept", { count: r.kept.length })} : ${detail}`);
  }
  return parts.join(" · ");
}
