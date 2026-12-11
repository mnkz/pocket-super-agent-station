import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { useTranslation } from "react-i18next";

interface Project {
  id: number;
  name: string;
  path: string;
  addedAt: number;
}

function Projects() {
  const { t } = useTranslation();
  const [projects, setProjects] = useState<Project[]>([]);
  const [error, setError] = useState<string>("");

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
              </button>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}

export default Projects;
