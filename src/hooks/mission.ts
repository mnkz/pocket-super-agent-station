import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useEffect } from "react";
import type { Agent } from "./data";
import { createResource } from "./resource";

export type MissionState =
  | "running"
  | "waiting"
  | "trust"
  | "interrupted"
  | "done"
  | "failed"
  | "stopped"
  | "queued"
  | "idle";

export interface MissionAsk {
  messageId: number;
  text: string;
  /** Millisecondes depuis l'epoch. */
  ts: number;
}

/** Un agent de n'importe quel projet, avec tout ce que la vue affiche (calculé en Rust). */
export interface MissionAgent extends Agent {
  projectName: string;
  state: MissionState;
  sessionId: number | null;
  /** Millisecondes depuis l'epoch ; `null` sans session dans cette exécution. */
  startedAt: number | null;
  endedAt: number | null;
  tokens: number;
  costUsd: number;
  /** Le coût vient des métriques en direct. */
  costLive: boolean;
  costPartial: boolean;
  lastLine: string | null;
  ask: MissionAsk | null;
  /** Budget par agent du projet, en USD. */
  limitUsd: number | null;
  /** L'écran de permission d'outil de la CLI attend l'utilisateur. */
  permission: boolean;
}

export interface MissionOverview {
  agents: MissionAgent[];
  active: number;
  pendingAsks: number;
  costTodayUsd: number;
  generatedAt: number;
}

export const missionRes = createResource<"all", MissionOverview>(() => invoke<MissionOverview>("mission_overview"));

/** Ordre d'urgence : ce qui attend l'utilisateur d'abord. */
export const STATE_ORDER: readonly MissionState[] = [
  "trust",
  "waiting",
  "running",
  "interrupted",
  "failed",
  "queued",
  "stopped",
  "done",
  "idle",
];

/**
 * Garde la vue d'ensemble à jour : événements Rust (sessions, consommation, chat, alertes)
 * et un rythme régulier pour la dernière ligne de sortie.
 */
export function useMissionLive(intervalMs: number): void {
  useEffect(() => {
    const reload = () => void missionRes.reload("all");
    reload();
    const events = ["sessions-changed", "agents-changed", "usage-changed", "live-changed", "chat-changed", "alerts-changed", "budget-changed"];
    const offs = events.map((e) => listen(e, reload));
    const timer = window.setInterval(reload, intervalMs);
    return () => {
      window.clearInterval(timer);
      for (const o of offs) void o.then((f) => f());
    };
  }, [intervalMs]);
}
