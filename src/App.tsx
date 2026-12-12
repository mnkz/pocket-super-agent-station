import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { FlaskConical, GitFork, LayoutDashboard, Settings as SettingsIcon } from "lucide-react";
import { LANG_STORAGE_KEY, resolveLanguage } from "./i18n";
import Projects, { type Project } from "./components/Projects";
import StatusBar from "./components/StatusBar";
import SettingsView from "./components/Settings";
import Dashboard from "./components/Dashboard";
import Bench from "./components/Bench";
import CliView from "./components/CliView";
import ActivityGraph from "./components/ActivityGraph";
import TerminalPanel from "./components/TerminalPanel";
import { useSessions } from "./hooks/useSessions";
import { errMsg } from "./hooks/resource";
import { settingsRes } from "./hooks/data";
import { listenUsage } from "./hooks/usage";
import { listenLive } from "./hooks/live";
import { listenPreviews } from "./hooks/preview";
import { listenAlerts } from "./hooks/alerts";
import { listenBench } from "./hooks/bench";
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
  const [home, setHome] = useState<boolean>(true);
  const [showSettings, setShowSettings] = useState<boolean>(false);
  const [showBench, setShowBench] = useState<boolean>(false);
  const [showClis, setShowClis] = useState<boolean>(false);
  const [settingsSection, setSettingsSection] = useState<string | null>(null);
  const language = settingsRes.use("all").data?.language;

  // Rust fait foi : la langue du réglage est appliquée dès qu'il est connu ou modifié.
  useEffect(() => {
    if (language === undefined) return;
    localStorage.setItem(LANG_STORAGE_KEY, language);
    void i18n.changeLanguage(resolveLanguage(language));
  }, [language, i18n]);

  useEffect(() => {
    listenUsage();
    listenLive();
    listenPreviews();
    listenBench();
  }, []);

  useEffect(() => {
    listenAlerts((a) => (a.failed ? toast.error(a.message) : toast.info(a.message)));
  }, [toast]);

  useEffect(() => {
    invoke<string>("app_version")
      .then(setVersion)
      .catch(() => setVersion("?"));
  }, []);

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
        </header>
        <div className="sidebar-scroll">
          <button
            type="button"
            className="nav-btn nav-btn--top"
            aria-pressed={home && !showSettings && !showBench && !showClis}
            onClick={() => {
              setHome(true);
              setShowSettings(false);
              setShowBench(false);
              setShowClis(false);
            }}
          >
            <LayoutDashboard size={14} aria-hidden="true" /> {t("nav.home")}
          </button>
          <button
            type="button"
            className="nav-btn nav-btn--top"
            aria-pressed={showBench && !showSettings}
            onClick={() => {
              setShowBench(true);
              setShowSettings(false);
              setShowClis(false);
            }}
          >
            <FlaskConical size={14} aria-hidden="true" /> {t("nav.bench")}
          </button>
          <Projects
            sessions={sessions}
            selectedId={project?.id ?? null}
            onSelect={setProject}
            onOpen={() => {
              setHome(false);
              setShowSettings(false);
              setShowBench(false);
              setShowClis(false);
            }}
            active={!home}
            onActivate={setActiveId}
            onAgentsChanged={onAgentsChanged}
          />
        </div>
        <footer className="sidebar-foot">
          <button
            type="button"
            className="nav-btn"
            aria-pressed={showSettings}
            onClick={() => {
              setSettingsSection(null);
              setShowSettings((v) => !v);
              setShowBench(false);
              setShowClis(false);
            }}
          >
            <SettingsIcon size={14} aria-hidden="true" /> {t("settings.open")}
          </button>
        </footer>
      </aside>
      <main className="main">
        <div className="main-top">
          {showSettings ? (
            <SettingsView onClose={() => setShowSettings(false)} section={settingsSection} />
          ) : showBench ? (
            <Bench />
          ) : home && showClis ? (
            <CliView />
          ) : home ? (
            <Dashboard
              onOpenClis={() => setShowClis(true)}
              onOpenProject={(p) => {
                setProject(p);
                setHome(false);
              }}
            />
          ) : (
            <ActivityGraph key={project?.id ?? 0} project={project} agentsVersion={agentsVersion}
              onOpenTerminal={setActiveId}
              onOpenSettings={() => {
                setSettingsSection("set-clis");
                setShowSettings(true);
              }}
            />
          )}
        </div>
        <TerminalPanel sessions={sessions} activeId={currentId} onSelect={setActiveId} onClose={closeSession} closing={closing} />
      </main>
      <StatusBar
        sessions={sessions}
        onOpenCliSettings={() => {
          setSettingsSection("set-clis");
          setShowSettings(true);
        }}
      />
    </div>
  );
}

export default App;
