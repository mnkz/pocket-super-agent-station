import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { useTranslation } from "react-i18next";
import { FolderGit2, FolderPlus, Terminal as TerminalIcon, Trash2 } from "lucide-react";
import type { SessionInfo } from "../hooks/useSessions";
import Agents, { type Agent } from "./Agents";

export interface Project {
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

interface Props {
  sessions: SessionInfo[];
  selectedId: number | null;
  onSelect: (project: Project | null) => void;
  onActivate: (sessionId: number) => void;
  onAgentsChanged: () => void;
}

function Projects({ sessions, selectedId, onSelect, onActivate, onAgentsChanged }: Props) {
  const { t } = useTranslation();
  const [projects, setProjects] = useState<Project[]>([]);
  const [loaded, setLoaded] = useState<boolean>(false);
  const [error, setError] = useState<string>("");
  const [clis, setClis] = useState<CliInfo[]>([]);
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
      .then((list) => {
        setProjects(list);
        setLoaded(true);
      })
      .catch((e: unknown) => setError(String(e)));
  }, []);

  // Garde une sélection valide.
  useEffect(() => {
    if (!loaded) return;
    if (!projects.some((p) => p.id === selectedId)) onSelect(projects[0] ?? null);
  }, [loaded, projects, selectedId, onSelect]);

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
      onActivate(id);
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
      onActivate(running.sessionId);
      return;
    }
    void (async () => {
      for (const s of sessions.filter((x) => x.agentId === agent.id)) {
        await invoke<void>("close_terminal", { id: s.sessionId }).catch(() => undefined);
      }
      await spawn(agent.projectId, null, agent.id);
    })();
  };

  const add = async () => {
    setError("");
    try {
      const dir = await open({ directory: true, multiple: false, title: t("projects.pickTitle") });
      if (typeof dir !== "string") return;
      const p = await invoke<Project>("add_project", { path: dir });
      await refresh();
      onSelect(p);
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
    <section className="projects" aria-label={t("projects.title")}>
      <div className="section-head">
        <h2 className="section-title">{t("projects.title")}</h2>
        <button
          type="button"
          className="icon-btn"
          aria-label={t("projects.add")}
          title={t("projects.add")}
          onClick={() => void add()}
        >
          <FolderPlus size={15} aria-hidden="true" />
        </button>
      </div>
      {error !== "" && <p role="alert" className="alert">{error}</p>}
      {loaded && projects.length === 0 ? (
        <div className="empty">
          <FolderGit2 size={28} aria-hidden="true" />
          <strong>{t("projects.emptyTitle")}</strong>
          <p className="muted small">{t("projects.emptyHint")}</p>
          <button type="button" className="btn btn--primary" onClick={() => void add()}>
            <FolderPlus size={14} aria-hidden="true" /> {t("projects.add")}
          </button>
        </div>
      ) : (
        <ul className="project-list">
          {projects.map((p) => (
            <li key={p.id} className={p.id === selectedId ? "project project--selected" : "project"}>
              <div className="project-head">
                <button
                  type="button"
                  className="project-main"
                  aria-label={t("projects.select", { name: p.name })}
                  aria-current={p.id === selectedId}
                  title={p.path}
                  onClick={() => onSelect(p)}
                >
                  <FolderGit2 size={15} aria-hidden="true" />
                  <span className="project-text">
                    <span className="project-name">{p.name}</span>
                    <span className="project-path mono">{p.path}</span>
                  </span>
                </button>
                <span className="row-hover">
                  <button
                    type="button"
                    className="icon-btn"
                    aria-label={t("projects.launchLabel", { name: p.name })}
                    aria-expanded={picking === p.id}
                    title={t("projects.launch")}
                    onClick={() => openPicker(p.id)}
                  >
                    <TerminalIcon size={14} aria-hidden="true" />
                  </button>
                  <button
                    type="button"
                    className="icon-btn icon-btn--danger"
                    aria-label={t("projects.removeLabel", { name: p.name })}
                    title={t("projects.remove")}
                    onClick={() => void remove(p.id)}
                  >
                    <Trash2 size={14} aria-hidden="true" />
                  </button>
                </span>
              </div>
              {picking === p.id && (
                <div className="chips">
                  {clis
                    .filter((c) => c.installed)
                    .map((c) => (
                      <button key={c.id} type="button" className="chip" onClick={() => launch(p.id, c.id)}>
                        {c.name}
                      </button>
                    ))}
                  <button type="button" className="chip" onClick={() => launch(p.id, null)}>
                    {t("projects.shell")}
                  </button>
                </div>
              )}
              <Agents
                projectId={p.id}
                sessions={sessions}
                onOpen={openAgent}
                onChanged={onAgentsChanged}
              />
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}

export default Projects;
