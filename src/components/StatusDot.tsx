import { Check, X } from "lucide-react";
import type { SessionInfo } from "../hooks/useSessions";

export type VisualStatus = "running" | "ok" | "failed" | "none" | "interrupted";

/** Statut d'affichage d'un agent, dérivé de ses sessions (présentation uniquement). */
export function visualStatus(
  agentId: number,
  sessions: SessionInfo[],
  sessionState?: "running" | "exited" | "interrupted" | null,
  sessionExit?: number | null,
): VisualStatus {
  const own = sessions.filter((s) => s.agentId === agentId);
  if (own.some((s) => s.status === "running")) return "running";
  if (sessionState === "interrupted" && own.length === 0) return "interrupted";
  const last = own[own.length - 1];
  // Plus de session (onglet fermé, redémarrage) : l'état persisté par Rust fait foi.
  if (last === undefined) {
    if (sessionState === "exited") return sessionExit === undefined || sessionExit === null || sessionExit === 0 ? "ok" : "failed";
    return "none";
  }
  return last.exitCode === 0 || last.exitCode === null ? "ok" : "failed";
}

interface Props {
  status: VisualStatus | "connected" | "disconnected" | "unknown";
  label: string;
}

function StatusDot({ status, label }: Props) {
  // Fin d'agent : coche ou croix, plus lisible qu'une simple pastille grise.
  if (status === "ok" || status === "failed") {
    const Icon = status === "ok" ? Check : X;
    return (
      <span className={`dot-icon dot-icon--${status}`} role="img" aria-label={label} title={label}>
        <Icon size={10} strokeWidth={3} aria-hidden="true" />
      </span>
    );
  }
  return <span className={`dot dot--${status}`} role="img" aria-label={label} title={label} />;
}

export default StatusDot;
