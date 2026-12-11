import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import Terminal from "./Terminal";
import type { SessionInfo } from "../hooks/useSessions";

interface Named {
  id: number;
  name: string;
}

interface CliInfo {
  id: string;
  name: string;
}

interface Props {
  sessions: SessionInfo[];
  activeId: number | null;
  onSelect: (id: number) => void;
  onClose: (id: number) => void;
}

function TerminalPanel({ sessions, activeId, onSelect, onClose }: Props) {
  const { t } = useTranslation();
  const [projects, setProjects] = useState<Named[]>([]);
  const [agents, setAgents] = useState<Named[]>([]);
  const [clis, setClis] = useState<CliInfo[]>([]);

  useEffect(() => {
    invoke<CliInfo[]>("detect_clis", { refresh: false })
      .then(setClis)
      .catch(() => undefined);
  }, []);

  const projectKey = [...new Set(sessions.map((s) => s.projectId))].join(",");
  const agentKey = sessions.map((s) => s.agentId ?? "-").join(",");
  useEffect(() => {
    const ids = projectKey === "" ? [] : projectKey.split(",").map(Number);
    invoke<Named[]>("list_projects")
      .then(setProjects)
      .catch(() => undefined);
    Promise.all(ids.map((projectId) => invoke<Named[]>("list_agents", { projectId })))
      .then((lists) => setAgents(lists.flat()))
      .catch(() => undefined);
  }, [projectKey, agentKey]);

  if (sessions.length === 0) return null;

  const label = (s: SessionInfo): string => {
    const base =
      (s.agentId !== null ? agents.find((a) => a.id === s.agentId)?.name : undefined) ??
      projects.find((p) => p.id === s.projectId)?.name ??
      String(s.projectId);
    const cli = s.cliId === null ? t("agents.shell") : (clis.find((c) => c.id === s.cliId)?.name ?? s.cliId);
    return `${base} · ${cli}`;
  };

  return (
    <div>
      <div role="tablist" aria-label={t("terminal.tabs")}>
        {sessions.map((s) => {
          const status =
            s.status === "running"
              ? t("terminal.running")
              : t("terminal.exited", { code: s.exitCode ?? "?" });
          return (
            <span key={s.sessionId}>
              <button
                type="button"
                role="tab"
                aria-selected={s.sessionId === activeId}
                onClick={() => onSelect(s.sessionId)}
              >
                <span
                  role="img"
                  aria-label={status}
                  title={status}
                  style={{ color: s.status === "running" ? "green" : "gray" }}
                >
                  ●
                </span>{" "}
                {label(s)}
              </button>
              <button
                type="button"
                aria-label={t("terminal.closeTab", { name: label(s) })}
                onClick={() => onClose(s.sessionId)}
              >
                ×
              </button>{" "}
            </span>
          );
        })}
      </div>
      {sessions.map((s) => (
        <Terminal key={s.sessionId} sessionId={s.sessionId} active={s.sessionId === activeId} />
      ))}
    </div>
  );
}

export default TerminalPanel;
