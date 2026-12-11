import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { useTranslation } from "react-i18next";
import Terminal from "./Terminal";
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

interface Session {
  key: number;
  projectId: number;
  cliId: string | null;
  agentId: number | null;
}

function Projects() {
  const { t } = useTranslation();
  const [projects, setProjects] = useState<Project[]>([]);
  const [error, setError] = useState<string>("");
  const [clis, setClis] = useState<CliInfo[]>([]);
  const [session, setSession] = useState<Session | null>(null);
  const nextKey = useRef<number>(0);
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
    invoke<CliInfo[]>("detect_clis")
      .then(setClis)
      .catch((e: unknown) => setError(String(e)));
  };

  const launch = (projectId: number, cliId: string | null) => {
    setPicking(null);
    nextKey.current += 1;
    setSession({ key: nextKey.current, projectId, cliId, agentId: null });
  };

  const openAgent = (agent: Agent) => {
    nextKey.current += 1;
    setSession({ key: nextKey.current, projectId: agent.projectId, cliId: null, agentId: agent.id });
  };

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
              <Agents projectId={p.id} onOpen={openAgent} />
            </li>
          ))}
        </ul>
      )}
      {session !== null && (
        <Terminal
          key={session.key}
          projectId={session.projectId}
          cliId={session.cliId}
          agentId={session.agentId}
          onClose={() => setSession(null)}
        />
      )}
    </section>
  );
}

export default Projects;
