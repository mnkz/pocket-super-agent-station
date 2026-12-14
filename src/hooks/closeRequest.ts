import { invoke } from "@tauri-apps/api/core";
import type { TFunction } from "i18next";
import { listen } from "@tauri-apps/api/event";
import { useEffect, useSyncExternalStore } from "react";
import { createResource } from "./resource";

export interface CloseReport {
  closed: number;
  removed: number;
  kept: KeptAgent[];
}

export interface KeptAgent {
  id: number;
  name: string;
  reason: string;
  detail?: string | null;
}

/**
 * « Tout clôturer » : la logique est en Rust. Rust émet `agents-changed` quand
 * les agents sont retirés : toutes les vues (barre latérale, graphe, terminal,
 * Mission control) se rechargent sur cet événement.
 */
export async function closeRequest(projectId: number): Promise<CloseReport> {
  return invoke<CloseReport>("close_request", { projectId });
}

/** Dernier rapport de clôture du projet, conservé par Rust tant qu'il reste des agents gardés. */
export const closeReportRes = createResource<number, CloseReport | null>((projectId) =>
  invoke<CloseReport | null>("last_close_report", { projectId }),
);

let reportListening = false;
export function listenCloseReport(): void {
  if (reportListening) return;
  reportListening = true;
  void listen<number>("agents-changed", (e) => void closeReportRes.reload(e.payload));
}

export interface DiscardPreview {
  files: string[];
  total: number;
  unmerged: number;
}

export interface DiscardAsk {
  agentId: number;
  name: string;
  preview: DiscardPreview;
}

let asked: DiscardAsk | null = null;
const askListeners = new Set<() => void>();
const setAsked = (v: DiscardAsk | null) => {
  asked = v;
  askListeners.forEach((l) => l());
};

/** Demande la confirmation « Jeter les fichiers non suivis et retirer » (liste lue par Rust). */
export async function askDiscard(agentId: number, name: string): Promise<void> {
  const preview = await invoke<DiscardPreview>("discard_preview", { agentId });
  setAsked({ agentId, name, preview });
}

export function cancelDiscard(): void {
  setAsked(null);
}

export async function confirmDiscard(agentId: number): Promise<void> {
  setAsked(null);
  await invoke<void>("discard_and_remove", { agentId });
}

export function useDiscardAsk(): DiscardAsk | null {
  return useSyncExternalStore(
    (l) => {
      askListeners.add(l);
      return () => askListeners.delete(l);
    },
    () => asked,
    () => asked,
  );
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

/** Agents gardés par la dernière clôture du projet (hors session en cours) : candidats à « jeter et retirer ». */
export function useKeptIds(projectId: number | null): Set<number> {
  useEffect(listenCloseReport, []);
  const report = closeReportRes.use(projectId).data;
  return new Set((report?.kept ?? []).filter((k) => k.reason !== "running").map((k) => k.id));
}
