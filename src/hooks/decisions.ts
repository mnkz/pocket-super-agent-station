import { useEffect, useMemo } from "react";
import { listen } from "@tauri-apps/api/event";
import { conflictsRes } from "./conflicts";
import { missionRes, useMissionLive, type MissionAgent } from "./mission";
import { lessonsRes, type Lesson } from "./rules";

/** Tout ce qui attend l'utilisateur dans un projet : une carte de décision par élément. */
export type Decision =
  | { id: string; kind: "ask"; agentId: number; agentName: string; messageId: number; text: string }
  | { id: string; kind: "trust"; agentId: number; agentName: string; sessionId: number }
  | { id: string; kind: "permission"; agentId: number; agentName: string; sessionId: number | null }
  | { id: string; kind: "conflict"; agentA: number; agentB: number; nameA: string; nameB: string; files: string[] }
  | { id: string; kind: "lesson"; lesson: Lesson }
  | { id: string; kind: "resume"; agentIds: number[] };

/** Demande de mise au premier plan d'une décision (notification, cloche) ; `seq` change à chaque demande. */
export interface DecisionFocus {
  seq: number;
  messageId: number | null;
}

/** Ordre d'affichage : les blocages d'abord. */
const KIND_ORDER: Record<Decision["kind"], number> = {
  trust: 0,
  permission: 1,
  ask: 2,
  conflict: 3,
  resume: 4,
  lesson: 5,
};

/** Décisions en attente d'un projet (calculées à partir des données déjà chargées). */
export function useDecisions(projectId: number | null): Decision[] {
  const overview = missionRes.use("all").data;
  const lessons = lessonsRes.use(projectId).data;
  const conflicts = conflictsRes.use(projectId).data;
  return useMemo(() => {
    if (projectId === null) return [];
    const agents: MissionAgent[] = (overview?.agents ?? []).filter((a) => a.projectId === projectId);
    const nameOf = (id: number): string => agents.find((a) => a.id === id)?.name ?? `#${id}`;
    const out: Decision[] = [];
    for (const a of agents) {
      if (a.state === "trust" && a.sessionId !== null) {
        out.push({ id: `trust-${a.id}`, kind: "trust", agentId: a.id, agentName: a.name, sessionId: a.sessionId });
      }
      if (a.permission) {
        out.push({ id: `permission-${a.id}`, kind: "permission", agentId: a.id, agentName: a.name, sessionId: a.sessionId });
      }
      if (a.ask !== null) {
        out.push({ id: `ask-${a.ask.messageId}`, kind: "ask", agentId: a.id, agentName: a.name, messageId: a.ask.messageId, text: a.ask.text });
      }
    }
    for (const p of conflicts?.pairs ?? []) {
      if (p.kind !== "conflict") continue;
      out.push({
        id: `conflict-${p.agentA}-${p.agentB}`,
        kind: "conflict",
        agentA: p.agentA,
        agentB: p.agentB,
        nameA: nameOf(p.agentA),
        nameB: nameOf(p.agentB),
        files: p.conflicting,
      });
    }
    const interrupted = agents.filter((a) => a.state === "interrupted" && a.reviewState === null).map((a) => a.id);
    if (interrupted.length > 0) out.push({ id: "resume", kind: "resume", agentIds: interrupted });
    for (const l of lessons ?? []) {
      if (l.status === "pending") out.push({ id: `lesson-${l.id}`, kind: "lesson", lesson: l });
    }
    return out.sort((x, y) => KIND_ORDER[x.kind] - KIND_ORDER[y.kind]);
  }, [projectId, overview, lessons, conflicts]);
}

/**
 * Garde à jour, pour tous les projets, les données dont dépendent les compteurs de décisions
 * (la liste des projets et l'onglet Demande). À monter une seule fois.
 */
export function useDecisionsLive(): void {
  useMissionLive(5000);
  useEffect(() => {
    const offs = [
      listen<number>("chat-changed", (e) => void lessonsRes.reload(e.payload)),
      listen<number>("conflicts-changed", (e) => void conflictsRes.reload(e.payload)),
    ];
    return () => {
      for (const o of offs) void o.then((f) => f());
    };
  }, []);
}
