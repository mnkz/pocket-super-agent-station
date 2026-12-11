import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useTranslation } from "react-i18next";
import { useSessions, type SessionInfo } from "../hooks/useSessions";
import type { Agent } from "./Agents";
import DiffView from "./DiffView";

interface Project {
  id: number;
  name: string;
  path: string;
}

interface DiffStats {
  filesChanged: number;
  insertions: number;
  deletions: number;
}

type AgentStatus = "running" | "exited" | "none";

const STATUS_COLOR: Record<AgentStatus, string> = {
  running: "#2e9e4f",
  exited: "#999999",
  none: "#cccccc",
};

function agentStatus(agent: Agent, sessions: SessionInfo[]): AgentStatus {
  const own = sessions.filter((s) => s.agentId === agent.id);
  if (own.some((s) => s.status === "running")) return "running";
  return own.length > 0 ? "exited" : "none";
}

const NODE_STYLE = {
  border: "1px solid #888888",
  borderRadius: "0.5em",
  padding: "0.5em 0.8em",
  minWidth: "12em",
  textAlign: "left",
} as const;

function ActivityGraph() {
  const { t } = useTranslation();
  const sessions = useSessions();
  const [projects, setProjects] = useState<Project[]>([]);
  const [projectId, setProjectId] = useState<number | null>(null);
  const [agents, setAgents] = useState<Agent[]>([]);
  const [stats, setStats] = useState<Record<number, DiffStats>>({});
  const [selected, setSelected] = useState<number | null>(null);
  const [tick, setTick] = useState<number>(0);
  const [error, setError] = useState<string>("");

  useEffect(() => {
    invoke<Project[]>("list_projects")
      .then((list) => {
        setProjects(list);
        setProjectId((cur) => cur ?? list[0]?.id ?? null);
      })
      .catch((e: unknown) => setError(String(e)));
  }, []);

  useEffect(() => {
    if (projectId === null) return;
    let disposed = false;
    invoke<Agent[]>("list_agents", { projectId })
      .then((list) => {
        if (!disposed) {
          setAgents(list);
          setStats({});
          setSelected(null);
        }
      })
      .catch((e: unknown) => {
        if (!disposed) setError(String(e));
      });
    return () => {
      disposed = true;
    };
  }, [projectId]);

  // Rafraîchissement à chaque changement de sessions.
  useEffect(() => {
    const unlisten = listen("sessions-changed", () => setTick((n) => n + 1));
    return () => {
      void unlisten.then((fn) => fn());
    };
  }, []);

  const anyRunning = agents.some((a) => agentStatus(a, sessions) === "running");

  // Toutes les 5 s tant qu'une session d'agent tourne.
  useEffect(() => {
    if (!anyRunning) return;
    const id = window.setInterval(() => setTick((n) => n + 1), 5000);
    return () => window.clearInterval(id);
  }, [anyRunning]);

  useEffect(() => {
    let disposed = false;
    for (const a of agents) {
      invoke<DiffStats>("agent_diff_stats", { agentId: a.id })
        .then((s) => {
          if (!disposed) setStats((cur) => ({ ...cur, [a.id]: s }));
        })
        .catch(() => undefined);
    }
    return () => {
      disposed = true;
    };
  }, [agents, tick]);

  const project = projects.find((p) => p.id === projectId) ?? null;
  const base = agents[0]?.baseBranch ?? "";
  const selectedAgent = agents.find((a) => a.id === selected) ?? null;

  if (projects.length === 0) {
    return (
      <section>
        <h2>{t("activity.title")}</h2>
        {error !== "" && <p role="alert">{error}</p>}
        <p>{t("activity.noProject")}</p>
      </section>
    );
  }

  return (
    <section>
      <h2>{t("activity.title")}</h2>
      <label>
        {t("activity.project")}{" "}
        <select
          value={projectId ?? ""}
          onChange={(e) => setProjectId(Number(e.target.value))}
        >
          {projects.map((p) => (
            <option key={p.id} value={p.id}>
              {p.name}
            </option>
          ))}
        </select>
      </label>
      {error !== "" && <p role="alert">{error}</p>}
      <div role="group" aria-label={t("activity.graph")} style={{ display: "flex", alignItems: "center", margin: "1em 0" }}>
        <div style={NODE_STYLE}>
          <strong>{project?.name}</strong>
          {base !== "" && (
            <div>
              <code>{base}</code>
            </div>
          )}
        </div>
        {agents.length === 0 ? (
          <p style={{ marginLeft: "1em" }}>{t("activity.empty")}</p>
        ) : (
          <>
            <svg width="40" height={Math.max(1, agents.length) * 90} aria-hidden="true" style={{ flexShrink: 0 }}>
              {agents.map((a, i) => {
                const cy = i * 90 + 45;
                const mid = (agents.length * 90) / 2;
                return (
                  <path key={a.id} d={`M0 ${mid} C 20 ${mid}, 20 ${cy}, 40 ${cy}`} fill="none" stroke="#888888" strokeWidth="2" />
                );
              })}
            </svg>
            <ul style={{ listStyle: "none", margin: 0, padding: 0 }}>
              {agents.map((a) => {
                const status = agentStatus(a, sessions);
                const s = stats[a.id];
                const label = t(`agents.status.${status}`);
                return (
                  <li key={a.id} style={{ height: 90, display: "flex", alignItems: "center" }}>
                    <button
                      type="button"
                      aria-label={t("activity.openDiff", { name: a.name })}
                      aria-pressed={selected === a.id}
                      onClick={() => setSelected(selected === a.id ? null : a.id)}
                      style={NODE_STYLE}
                    >
                      <span
                        role="img"
                        aria-label={label}
                        title={label}
                        style={{
                          display: "inline-block",
                          width: "0.7em",
                          height: "0.7em",
                          borderRadius: "50%",
                          background: STATUS_COLOR[status],
                          marginRight: "0.5em",
                        }}
                      />
                      <strong>{a.name}</strong>{" "}
                      <small>{a.cliId ?? t("activity.shell")}</small>
                      <div>
                        <code>{a.branch}</code>
                      </div>
                      <small>
                        {s === undefined
                          ? t("activity.statsLoading")
                          : t("activity.stats", { ins: s.insertions, del: s.deletions, files: s.filesChanged })}
                      </small>
                    </button>
                  </li>
                );
              })}
            </ul>
          </>
        )}
      </div>
      {selectedAgent !== null && (
        <DiffView
          agentId={selectedAgent.id}
          agentName={selectedAgent.name}
          refreshKey={tick}
          onClose={() => setSelected(null)}
        />
      )}
    </section>
  );
}

export default ActivityGraph;
