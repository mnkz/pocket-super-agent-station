import { useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { useTranslation } from "react-i18next";
import { FolderGit2, FolderPlus, Loader2, Terminal as TerminalIcon, Trash2 } from "lucide-react";
import { clisRes, launchable, projectsRes, type Project } from "../hooks/data";
import { errMsg } from "../hooks/resource";
import { useToast } from "../hooks/useToast";
import type { SessionInfo } from "../hooks/useSessions";
import { useDecisions } from "../hooks/decisions";
import Agents, { type Agent } from "./Agents";

export type { Project } from "../hooks/data";

interface Props {
  sessions: SessionInfo[];
  selectedId: number | null;
  onSelect: (project: Project | null) => void;
  /** Choix explicite de l'utilisateur (clic ou ajout), pas la sélection automatique. */
  onOpen: (project: Project) => void;
  /** Coulisses d'un agent : ouvre le projet et son tiroir. */
  onBackstage: (projectId: number, agentId: number) => void;
  /** Faux sur l'accueil : aucun projet n'est mis en avant. */
  active: boolean;
  onActivate: (sessionId: number) => void;
  onAgentsChanged: () => void;
}

/** Nombre de décisions en attente d'un projet, à côté de son nom dans la liste. */
function DecisionBadge({ projectId }: { projectId: number }) {
  const { t } = useTranslation();
  const count = useDecisions(projectId).length;
  if (count === 0) return null;
  return (
    <span className="count-badge project-decisions" data-testid="project-decisions" title={t("decisions.count", { count })}>
      {count}
    </span>
  );
}

function Projects({ sessions, selectedId, onSelect, onOpen, onBackstage, active, onActivate, onAgentsChanged }: Props) {
  const { t } = useTranslation();
  const toast = useToast();
  const { data, loading, error: loadError, reload } = projectsRes.use("all");
  const projects = useMemo(() => data ?? [], [data]);
  const loaded = data !== undefined;
  const clis = clisRes.use("all");
  const [picking, setPicking] = useState<number | null>(null);
  const [adding, setAdding] = useState<boolean>(false);
  const [removing, setRemoving] = useState<number | null>(null);
  const [launching, setLaunching] = useState<number | null>(null);
  const [opening, setOpening] = useState<number | null>(null);

  // Garde une sélection valide.
  useEffect(() => {
    if (!loaded) return;
    if (!projects.some((p) => p.id === selectedId)) onSelect(projects[0] ?? null);
  }, [loaded, projects, selectedId, onSelect]);

  const openPicker = (projectId: number) => {
    setPicking(picking === projectId ? null : projectId);
  };

  /** Lance un terminal ; retourne vrai si la session a démarré. */
  const spawn = async (projectId: number, cliId: string | null, agentId: number | null): Promise<void> => {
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
      toast.error(`${t("projects.launchFailed")} : ${errMsg(e)}`);
    }
  };

  const launch = (projectId: number, cliId: string | null) => {
    setPicking(null);
    setLaunching(projectId);
    void spawn(projectId, cliId, null).finally(() => setLaunching(null));
  };

  const openAgent = (agent: Agent) => {
    const running = sessions.find((s) => s.agentId === agent.id && s.status === "running");
    if (running !== undefined) {
      onActivate(running.sessionId);
      return;
    }
    setOpening(agent.id);
    void (async () => {
      for (const s of sessions.filter((x) => x.agentId === agent.id)) {
        await invoke<void>("close_terminal", { id: s.sessionId }).catch(() => undefined);
      }
      await spawn(agent.projectId, null, agent.id);
    })().finally(() => setOpening(null));
  };

  const add = async () => {
    if (adding) return;
    setAdding(true);
    try {
      const dir = await open({ directory: true, multiple: false, title: t("projects.pickTitle") });
      if (typeof dir !== "string") return;
      const p = await invoke<Project>("add_project", { path: dir });
      projectsRes.set("all", [...projects, p]);
      onSelect(p);
      onOpen(p);
      toast.success(t("projects.added", { name: p.name }));
    } catch (e) {
      toast.error(`${t("projects.addFailed")} : ${errMsg(e)}`);
    } finally {
      setAdding(false);
    }
  };

  const remove = async (project: Project) => {
    setRemoving(project.id);
    try {
      await invoke<void>("remove_project", { id: project.id });
      projectsRes.set(
        "all",
        projects.filter((p) => p.id !== project.id),
      );
      toast.success(t("projects.removed", { name: project.name }));
    } catch (e) {
      toast.error(`${t("projects.removeFailed")} : ${errMsg(e)}`);
    } finally {
      setRemoving(null);
    }
  };

  const addIcon = adding ? (
    <Loader2 size={15} className="spin" aria-hidden="true" />
  ) : (
    <FolderPlus size={15} aria-hidden="true" />
  );

  return (
    <section className="projects" aria-label={t("projects.title")}>
      <div className="section-head">
        <h2 className="section-title with-icon">
          <FolderGit2 size={16} aria-hidden="true" />
          {t("nav.myProjects")}
        </h2>
        <button
          type="button"
          className="icon-btn"
          aria-label={t("projects.add")}
          title={t("projects.add")}
          disabled={adding}
          aria-busy={adding}
          onClick={() => void add()}
        >
          {addIcon}
        </button>
      </div>
      {!loaded && loading && (
        <div className="skeleton-list" role="status" aria-label={t("projects.loading")}>
          <span className="skeleton skeleton-row" />
          <span className="skeleton skeleton-row" />
        </div>
      )}
      {!loaded && !loading && loadError !== "" && (
        <div className="empty">
          <p role="alert" className="alert">{`${t("projects.loadFailed")} : ${loadError}`}</p>
          <button type="button" className="btn btn--soft" onClick={() => void reload()}>
            {t("projects.retry")}
          </button>
        </div>
      )}
      {loaded && projects.length === 0 ? (
        <div className="empty">
          <FolderGit2 size={28} aria-hidden="true" />
          <strong>{t("projects.emptyTitle")}</strong>
          <p className="muted small">{t("projects.emptyHint")}</p>
          <button type="button" className="btn btn--primary" disabled={adding} onClick={() => void add()}>
            {adding ? <Loader2 size={14} className="spin" aria-hidden="true" /> : <FolderPlus size={14} aria-hidden="true" />}{" "}
            {adding ? t("projects.adding") : t("projects.add")}
          </button>
        </div>
      ) : (
        loaded && (
        <ul className="project-list">
          {projects.map((p) => (
            <li key={p.id} className={active && p.id === selectedId ? "project project--selected" : "project"}>
              <div className="project-head">
                <button
                  type="button"
                  className="project-main"
                  aria-label={t("projects.select", { name: p.name })}
                  aria-current={active && p.id === selectedId}
                  title={p.path}
                  onClick={() => {
                    onSelect(p);
                    onOpen(p);
                  }}
                >
                  <FolderGit2 size={15} aria-hidden="true" />
                  <span className="project-text">
                    <span className="project-name">{p.name}</span>
                    <span className="project-path mono">{p.path}</span>
                  </span>
                  <DecisionBadge projectId={p.id} />
                </button>
                <span className="row-hover">
                  <button
                    type="button"
                    className="icon-btn"
                    aria-label={t("projects.launchLabel", { name: p.name })}
                    aria-expanded={picking === p.id}
                    title={t("projects.launch")}
                    disabled={launching === p.id}
                    aria-busy={launching === p.id}
                    onClick={() => openPicker(p.id)}
                  >
                    {launching === p.id ? (
                      <Loader2 size={14} className="spin" aria-hidden="true" />
                    ) : (
                      <TerminalIcon size={14} aria-hidden="true" />
                    )}
                  </button>
                  <button
                    type="button"
                    className="icon-btn icon-btn--danger"
                    aria-label={t("projects.removeLabel", { name: p.name })}
                    title={t("projects.remove")}
                    disabled={removing === p.id}
                    aria-busy={removing === p.id}
                    onClick={() => void remove(p)}
                  >
                    {removing === p.id ? (
                      <Loader2 size={14} className="spin" aria-hidden="true" />
                    ) : (
                      <Trash2 size={14} aria-hidden="true" />
                    )}
                  </button>
                </span>
              </div>
              {picking === p.id && (
                <div className="chips">
                  {clis.data === undefined && clis.loading && (
                    <span className="busy-note" role="status">
                      <Loader2 size={12} className="spin" aria-hidden="true" /> {t("projects.pickerLoading")}
                    </span>
                  )}
                  {(clis.data ?? [])
                    .filter(launchable)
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
                onBackstage={(a) => onBackstage(p.id, a.id)}
                openingId={opening}
                onChanged={onAgentsChanged}
              />
            </li>
          ))}
        </ul>
        )
      )}
    </section>
  );
}

export default Projects;
