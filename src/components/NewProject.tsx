import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import { useTranslation } from "react-i18next";
import { Loader2 } from "lucide-react";
import "../palette.css";
import type { Project } from "../hooks/data";
import { errMsg } from "../hooks/resource";

type Mode = "create" | "clone" | "existing";

interface CloneEvent {
  op: number;
  line: string;
  percent: number | null;
  done: boolean;
  project: Project | null;
  error: string | null;
}

interface Props {
  onClose: () => void;
  /** Projet créé ou cloné, déjà enregistré par le cœur. */
  onCreated: (project: Project) => void;
  /** Choix d'un dossier existant : même ajout qu'avant. */
  onPickExisting: () => void;
}

/** Modale « Nouveau projet » : créer, cloner ou ajouter un dossier existant. */
function NewProject({ onClose, onCreated, onPickExisting }: Props) {
  const { t } = useTranslation();
  const ref = useRef<HTMLDivElement>(null);
  const [mode, setMode] = useState<Mode>("create");
  const [name, setName] = useState("");
  const [url, setUrl] = useState("");
  const [parent, setParent] = useState("");
  const [initGit, setInitGit] = useState(true);
  const [gitOk, setGitOk] = useState(true);
  const [busy, setBusy] = useState(false);
  const [progress, setProgress] = useState<{ line: string; percent: number | null } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const opRef = useRef<number | null>(null);
  const pending = useRef<CloneEvent[]>([]);

  useEffect(() => {
    ref.current?.focus();
    void invoke<string>("project_default_parent").then(setParent);
    void invoke<boolean>("git_available").then((ok) => {
      setGitOk(ok);
      if (!ok) setInitGit(false);
    });
  }, []);

  const handle = (ev: CloneEvent) => {
    if (!ev.done) {
      setProgress({ line: ev.line, percent: ev.percent });
      return;
    }
    setBusy(false);
    if (ev.project) onCreated(ev.project);
    else setError(ev.error ?? t("newProject.failed"));
  };

  useEffect(() => {
    const un = listen<CloneEvent>("project-clone", (e) => {
      if (opRef.current === null) pending.current.push(e.payload);
      else if (e.payload.op === opRef.current) handle(e.payload);
    });
    return () => void un.then((f) => f());
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || busy) return;
      e.preventDefault();
      e.stopPropagation();
      onClose();
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [busy, onClose]);

  const pickParent = async () => {
    const dir = await open({ directory: true, multiple: false, title: t("newProject.pickTitle"), defaultPath: parent || undefined });
    if (typeof dir === "string") setParent(dir);
  };

  const effectiveName = mode === "clone" && name.trim() === "" ? nameFromUrl(url) : name.trim();
  const sep = parent.includes("\\") ? "\\" : "/";
  const ready = parent.trim() !== "" && (mode === "create" ? name.trim() !== "" : url.trim() !== "" && gitOk);

  const submit = async () => {
    if (busy || !ready) return;
    setBusy(true);
    setError(null);
    setProgress(null);
    try {
      if (mode === "create") {
        const p = await invoke<Project>("project_create", { parent, name, initGit });
        onCreated(p);
        return;
      }
      opRef.current = null;
      pending.current = [];
      const op = await invoke<number>("project_clone", { url, parent, name: name.trim() === "" ? null : name });
      opRef.current = op;
      for (const ev of pending.current.filter((x) => x.op === op)) handle(ev);
      pending.current = [];
    } catch (e) {
      setError(errMsg(e));
      setBusy(false);
    }
  };

  const modes: Mode[] = ["create", "clone", "existing"];
  const modeLabel: Record<Mode, string> = {
    create: t("newProject.modeCreate"),
    clone: t("newProject.modeClone"),
    existing: t("newProject.modeExisting"),
  };

  return (
    <div
      className="palette-backdrop"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget && !busy) onClose();
      }}
    >
      <div ref={ref} className="palette discard-dialog" role="dialog" aria-modal="true" aria-labelledby="newproject-title" tabIndex={-1} data-testid="new-project">
        <h3 id="newproject-title">{t("newProject.title")}</h3>
        <div className="chat-done-actions" role="tablist">
          {modes.map((m) => (
            <button
              key={m}
              type="button"
              role="tab"
              aria-selected={mode === m}
              disabled={busy}
              className={`btn btn--sm ${mode === m ? "btn--primary" : "btn--soft"}`}
              data-testid={`new-project-mode-${m}`}
              onClick={() => {
                setMode(m);
                setError(null);
              }}
            >
              {modeLabel[m]}
            </button>
          ))}
        </div>
        {mode === "existing" ? (
          <>
            <p className="muted small">{t("newProject.existingHint")}</p>
            <button type="button" className="btn btn--primary btn--sm" data-testid="new-project-existing" onClick={onPickExisting}>
              {t("newProject.pickExisting")}
            </button>
          </>
        ) : (
          <>
            {mode === "clone" && (
              <label className="field">
                {t("newProject.url")}
                <input value={url} onChange={(e) => setUrl(e.target.value)} placeholder={t("newProject.urlPlaceholder")} disabled={busy} data-testid="new-project-url" />
              </label>
            )}
            <label className="field">
              {t("newProject.name")}
              <input
                value={name}
                onChange={(e) => setName(e.target.value)}
                placeholder={mode === "clone" ? nameFromUrl(url) : undefined}
                disabled={busy}
                data-testid="new-project-name"
                onKeyDown={(e) => {
                  if (e.key === "Enter") void submit();
                }}
              />
            </label>
            <div className="field">
              <label htmlFor="newproject-parent">{t("newProject.parent")}</label>
              <div className="chat-done-actions">
                <input id="newproject-parent" value={parent} onChange={(e) => setParent(e.target.value)} disabled={busy} data-testid="new-project-parent" />
                <button type="button" className="btn btn--soft btn--sm" disabled={busy} onClick={() => void pickParent()}>
                  {t("newProject.browse")}
                </button>
              </div>
            </div>
            {effectiveName !== "" && parent !== "" && (
              <p className="muted small">{t("newProject.target", { path: `${parent}${sep}${effectiveName}` })}</p>
            )}
            {mode === "create" && (
              <label className="field--inline">
                <input type="checkbox" checked={initGit} disabled={busy || !gitOk} onChange={(e) => setInitGit(e.target.checked)} data-testid="new-project-git" /> {t("newProject.initGit")}
              </label>
            )}
            {!gitOk && <p className="muted small">{t("newProject.noGit")}</p>}
            {progress && (
              <p className="muted small" role="status" data-testid="new-project-progress">
                {progress.percent !== null ? `${progress.percent} % · ` : ""}
                {progress.line}
              </p>
            )}
            {error && (
              <p className="small" role="alert" data-testid="new-project-error">
                {t("newProject.failed")} : {error}
              </p>
            )}
            <div className="chat-done-actions">
              <button type="button" className="btn btn--primary btn--sm" disabled={busy || !ready} data-testid="new-project-submit" onClick={() => void submit()}>
                {busy && <Loader2 size={14} className="spin" aria-hidden="true" />}{" "}
                {mode === "create" ? (busy ? t("newProject.creating") : t("newProject.create")) : busy ? t("newProject.cloning") : t("newProject.clone")}
              </button>
              <button type="button" className="btn btn--soft btn--sm" disabled={busy} onClick={onClose}>
                {t("newProject.cancel")}
              </button>
            </div>
          </>
        )}
      </div>
    </div>
  );
}

/** Même déduction que le cœur (`name_from_url`), pour l'aperçu seulement. */
function nameFromUrl(url: string): string {
  const last = url.trim().replace(/[/\\]+$/, "").split(/[/:\\]/).pop() ?? "";
  return last.replace(/\.git$/, "");
}

export default NewProject;
