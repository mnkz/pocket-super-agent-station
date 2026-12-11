import { useEffect } from "react";
import { listenSessions, sessionsRes } from "./data";

export type { SessionInfo } from "./data";
import type { SessionInfo } from "./data";

const NO_SESSIONS: SessionInfo[] = [];

/** Sessions partagées : un seul écouteur et une seule requête pour toute l'app. */
export function useSessions(): SessionInfo[] {
  const { data } = sessionsRes.use("all");
  useEffect(listenSessions, []);
  return data ?? NO_SESSIONS;
}
