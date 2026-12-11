import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

export interface SessionInfo {
  sessionId: number;
  projectId: number;
  agentId: number | null;
  cliId: string | null;
  status: "running" | "exited";
  exitCode: number | null;
  startedAt: number;
}

export function useSessions(): SessionInfo[] {
  const [sessions, setSessions] = useState<SessionInfo[]>([]);

  useEffect(() => {
    let disposed = false;
    const load = () => {
      invoke<SessionInfo[]>("list_sessions")
        .then((list) => {
          if (!disposed) setSessions(list);
        })
        .catch(() => undefined);
    };
    load();
    const unlisten = listen("sessions-changed", load);
    return () => {
      disposed = true;
      void unlisten.then((fn) => fn());
    };
  }, []);

  return sessions;
}
