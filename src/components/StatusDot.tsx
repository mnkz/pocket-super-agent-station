import type { SessionInfo } from "../hooks/useSessions";

export type VisualStatus = "running" | "ok" | "failed" | "none" | "interrupted";

/** Statut d'affichage d'un agent, dérivé de ses sessions (présentation uniquement). */
export function visualStatus(
  agentId: number,
  sessions: SessionInfo[],
  sessionState?: "running" | "exited" | "interrupted" | null,
): VisualStatus {
  const own = sessions.filter((s) => s.agentId === agentId);
  if (own.some((s) => s.status === "running")) return "running";
  if (sessionState === "interrupted" && own.length === 0) return "interrupted";
  const last = own[own.length - 1];
  if (last === undefined) return "none";
  return last.exitCode === 0 || last.exitCode === null ? "ok" : "failed";
}

interface Props {
  status: VisualStatus | "connected" | "disconnected" | "unknown";
  label: string;
}

function StatusDot({ status, label }: Props) {
  return <span className={`dot dot--${status}`} role="img" aria-label={label} title={label} />;
}

export default StatusDot;
