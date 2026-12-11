import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { useTranslation } from "react-i18next";
import TerminalPanel from "./TerminalPanel";
import { useSessions } from "../hooks/useSessions";
import Agents, { type Agent } from "./Agents";

interface Project {
  id: number;
  name: string;
  path: string;
  addedAt: number;
}

interface CliInfo {
  id: string;
  name: string;
  installed: boolean;
}

function Projects() {
  const { t } = useTranslation();
  const [projects, setProjects] = useState<Project[]>([]);
  const [error, setError] = useState<string>("");
  const [clis, setClis] = useState<CliInfo[]>([]);
  const sessions = useSessions();
  const [activeId, setActiveId] = useState<number | null>(null);
  const [picking, setPicking] = useState<number | null>(null);

  const refresh = useCallback(async () => {
    try {
      setProjects(await invoke<Project[]>("list_projects"));
    } catch (e) {
      setError(String(e));
    }
  }, []);

  useEffect(() => {
    invoke<Project[]>("list_projects")
      .then(setProjects)
      .catch((e: unknown) => setError(String(e)));
  }, []);

  const openPicker = (projectId: number) => {
    if (picking === projectId) {
      setPicking(null);
      return;
    }
    setPicking(projectId);
    invoke<CliInfo[]>("detect_clis", { refresh: false })
      .then(setClis)
      .catch((e: unknown) => setError(String(e)));
  };

  const spawn = async (projectId: number, cliId: string | null, agentId: number | null) => {
    setError("");
    try {
      const id = await invoke<number>("spawn_terminal", {
        projectId,
        cliId,
        agentId,
        cols: 80,
        rows: 24,
      });
      setActiveId(id);
    } catch (e) {
      setError(String(e));
    }
  };

  const launch = (projectId: number, cliId: string | null) => {
    setPicking(null);
    void spawn(projectId, cliId, null);
  };

  const openAgent = (agent: Agent) => {
    const running = sessions.find((s) => s.agentId === agent.id && s.status === "running");
    if (running !== undefined) {
      setActiveId(running.sessionId);
      return;
    }
    void (async () => {
      for (const s of sessions.filter((x) => x.agentId === agent.id)) {
        await invoke<void>("close_terminal", { id: s.sessionId }).catch(() => undefined);
      }
      await spawn(agent.projectId, null, agent.id);
    })();
  };

  const closeSession = (id: number) => {
    invoke<void>("close_terminal", { id }).catch((e: unknown) => setError(String(e)));
  };

  const currentId = sessions.some((s) => s.sessionId === activeId)
    ? activeId
    : (sessions[sessions.length - 1]?.sessionId ?? null);

  const add = async () => {
    setError("");
    try {
      const dir = await open({ directory: true, multiple: false, title: t("projects.pickTitle") });
      if (typeof dir !== "string") return;
      await invoke<Project>("add_project", { path: dir });
      await refresh();
    } catch (e) {
      setError(String(e));
    }
  };

  const remove = async (id: number) => {
    setError("");
    try {
      await invoke<void>("remove_project", { id });
      await refresh();
    } catch (e) {
      setError(String(e));
    }
  };

  return (
    <section>
      <h2>{t("projects.title")}</h2>
      <button type="button" onClick={() => void add()}>
        {t("projects.add")}
      </button>
      {error !== "" && <p role="alert">{error}</p>}
      {projects.length === 0 ? (
        <p>{t("projects.empty")}</p>
      ) : (
        <ul>
          {projects.map((p) => (
            <li key={p.id}>
              <strong>{p.name}</strong> <small>{p.path}</small>{" "}
              <button
                type="button"
                aria-label={t("projects.removeLabel", { name: p.name })}
                onClick={() => void remove(p.id)}
              >
                {t("projects.remove")}
              </button>{" "}
              <button
                type="button"
                aria-label={t("projects.launchLabel", { name: p.name })}
                onClick={() => openPicker(p.id)}
              >
                {t("projects.launch")}
              </button>
              {picking === p.id && (
                <span>
                  {" "}
                  {clis
                    .filter((c) => c.installed)
                    .map((c) => (
                      <button key={c.id} type="button" onClick={() => launch(p.id, c.id)}>
                        {c.name}
                      </button>
                    ))}
                  <button type="button" onClick={() => launch(p.id, null)}>
                    {t("projects.shell")}
                  </button>
                </span>
              )}
              <Agents projectId={p.id} sessions={sessions} onOpen={openAgent} />
            </li>
          ))}
        </ul>
      )}
      <TerminalPanel
        sessions={sessions}
        activeId={currentId}
        onSelect={setActiveId}
        onClose={closeSession}
      />
    </section>
  );
}

export default Projects;
