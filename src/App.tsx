import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { GitFork, Settings as SettingsIcon } from "lucide-react";
import { LANG_STORAGE_KEY, resolveLanguage } from "./i18n";
import Projects, { type Project } from "./components/Projects";
import Clis from "./components/Clis";
import SettingsView from "./components/Settings";
import ActivityGraph from "./components/ActivityGraph";
import TerminalPanel from "./components/TerminalPanel";
import { useSessions } from "./hooks/useSessions";
import { errMsg } from "./hooks/resource";
import { settingsRes, updateSettings } from "./hooks/data";
import { listenUsage } from "./hooks/usage";
import { listenAlerts } from "./hooks/alerts";
import AlertsBell from "./components/AlertsBell";
import { useToast } from "./hooks/useToast";

function App() {
  const { t, i18n } = useTranslation();
  const [version, setVersion] = useState<string>("");
  const toast = useToast();
  const sessions = useSessions();
  const [closing, setClosing] = useState<ReadonlySet<number>>(new Set());
  const [project, setProject] = useState<Project | null>(null);
  const [activeId, setActiveId] = useState<number | null>(null);
  const [agentsVersion, setAgentsVersion] = useState<number>(0);
  const [view, setView] = useState<"project" | "settings">("project");
  const language = settingsRes.use("all").data?.language;

  // Rust fait foi : la langue du réglage est appliquée dès qu'il est connu ou modifié.
  useEffect(() => {
    if (language === undefined) return;
    localStorage.setItem(LANG_STORAGE_KEY, language);
    void i18n.changeLanguage(resolveLanguage(language));
  }, [language, i18n]);

  useEffect(() => {
    listenUsage();
  }, []);

  useEffect(() => {
    listenAlerts((a) => (a.failed ? toast.error(a.message) : toast.info(a.message)));
  }, [toast]);

  useEffect(() => {
    invoke<string>("app_version")
      .then(setVersion)
      .catch(() => setVersion("?"));
  }, []);

  const changeLanguage = (lng: "fr" | "en") => {
    updateSettings({ language: lng }).catch((e: unknown) =>
      toast.error(`${t("settings.saveFailed")} : ${errMsg(e)}`),
    );
  };

  const closeSession = (id: number) => {
    setClosing((cur) => new Set(cur).add(id));
    invoke<void>("close_terminal", { id })
      .catch((e: unknown) => toast.error(`${t("terminal.closeFailed")} : ${errMsg(e)}`))
      .finally(() =>
        setClosing((cur) => {
          const next = new Set(cur);
          next.delete(id);
          return next;
        }),
      );
  };

  const onAgentsChanged = useCallback(() => setAgentsVersion((n) => n + 1), []);

  const currentId = sessions.some((s) => s.sessionId === activeId)
    ? activeId
    : (sessions[sessions.length - 1]?.sessionId ?? null);

  return (
    <div className="app">
      <aside className="sidebar">
        <header className="brand">
          <GitFork className="brand-mark" size={20} strokeWidth={1.5} aria-hidden="true" />
          <div className="brand-text">
            <h1 className="brand-name">{t("app.name")}</h1>
            <span className="mono muted small">v{version}</span>
          </div>
          <AlertsBell />
          <div className="seg" role="group" aria-label={t("language.label")}>
            <button type="button" onClick={() => changeLanguage("fr")} aria-pressed={i18n.language === "fr"}>
              {t("language.fr")}
            </button>
            <button type="button" onClick={() => changeLanguage("en")} aria-pressed={i18n.language === "en"}>
              {t("language.en")}
            </button>
          </div>
        </header>
        <div className="sidebar-scroll">
          <Projects
            sessions={sessions}
            selectedId={project?.id ?? null}
            onSelect={setProject}
            onActivate={setActiveId}
            onAgentsChanged={onAgentsChanged}
          />
        </div>
        <footer className="sidebar-foot">
          <Clis onOpenSettings={() => setView("settings")} />
          <button
            type="button"
            className="nav-btn"
            aria-pressed={view === "settings"}
            onClick={() => setView((v) => (v === "settings" ? "project" : "settings"))}
          >
            <SettingsIcon size={14} aria-hidden="true" /> {t("settings.open")}
          </button>
        </footer>
      </aside>
      <main className="main">
        <div className="main-top">
          {view === "settings" ? (
            <SettingsView onClose={() => setView("project")} />
          ) : (
            <ActivityGraph key={project?.id ?? 0} project={project} agentsVersion={agentsVersion} />
          )}
        </div>
        <TerminalPanel sessions={sessions} activeId={currentId} onSelect={setActiveId} onClose={closeSession} closing={closing} />
      </main>
    </div>
  );
}

export default App;
