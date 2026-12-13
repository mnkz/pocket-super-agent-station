import { useCallback, useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { FlaskConical, GitFork, LayoutDashboard, LayoutGrid, Library, Settings as SettingsIcon } from "lucide-react";
import { LANG_STORAGE_KEY, resolveLanguage } from "./i18n";
import Projects, { type Project } from "./components/Projects";
import StatusBar from "./components/StatusBar";
import Savings from "./components/Savings";
import SettingsView from "./components/Settings";
import SettingsNav, {
  SETTINGS_CAT_STORAGE_KEY,
  categoryOfBlock,
  isCategoryId,
  type SettingsCategoryId,
} from "./components/SettingsNav";
import Dashboard from "./components/Dashboard";
import Bench from "./components/Bench";
import CliView from "./components/CliView";
import Skills from "./components/Skills";
import { registerSkillsNav } from "./hooks/skills";
import ActivityGraph from "./components/ActivityGraph";
import TerminalPanel from "./components/TerminalPanel";
import { useSessions } from "./hooks/useSessions";
import { errMsg } from "./hooks/resource";
import { projectsRes, settingsRes } from "./hooks/data";
import MissionControl from "./components/MissionControl";
import CommandPalette, { type PaletteNav } from "./components/CommandPalette";
import { listenUsage } from "./hooks/usage";
import { listenLive } from "./hooks/live";
import { listenPreviews } from "./hooks/preview";
import { listenAlerts } from "./hooks/alerts";
import { listenBench } from "./hooks/bench";
import AlertsBell from "./components/AlertsBell";
import Onboarding from "./components/Onboarding";
import { DemoBar } from "./components/DemoBar";
import { demoRes, listenDemo } from "./hooks/demo";
import { listen } from "@tauri-apps/api/event";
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
  const [showMission, setShowMission] = useState<boolean>(false);
  const [showSkills, setShowSkills] = useState<boolean>(false);
  const [showSavings, setShowSavings] = useState<boolean>(false);
  const [settingsSection, setSettingsSection] = useState<string | null>(null);
  const [settingsCat, setSettingsCat] = useState<SettingsCategoryId>(() => {
    const saved = localStorage.getItem(SETTINGS_CAT_STORAGE_KEY);
    return isCategoryId(saved) ? saved : "general";
  });
  const [settingsQuery, setSettingsQuery] = useState<string>("");
  const [onboardingOpen, setOnboardingOpen] = useState<boolean>(false);
  const settingsData = settingsRes.use("all").data;
  const language = settingsData?.language;
  const projectsData = projectsRes.use("all").data;
  const demoActive = demoRes.use("all").data?.active === true;
  // Premier lancement : aucun projet et prise en main ni faite ni passée.
  const firstRun =
    settingsData !== undefined &&
    !settingsData.onboardingDone &&
    projectsData !== undefined &&
    projectsData.length === 0 &&
    !demoActive;
  const showOnboarding = !showSettings && (onboardingOpen || firstRun);

  // Mise à jour signalée au démarrage (réglage opt-in) : un simple toast.
  useEffect(() => {
    const off = listen<string>("update-available", (e) => {
      toast.info(i18n.t("settings.about.update.startupToast", { version: e.payload }));
    });
    return () => {
      void off.then((f) => f());
    };
  }, [toast, i18n]);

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
    listenDemo();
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

  const selectSettings = useCallback((cat: SettingsCategoryId, block: string | null) => {
    localStorage.setItem(SETTINGS_CAT_STORAGE_KEY, cat);
    setSettingsCat(cat);
    setSettingsSection(block);
  }, []);

  const openSettingsAt = useCallback(
    (block: string) => {
      const cat = categoryOfBlock(block);
      if (cat !== null) selectSettings(cat, block);
      setShowSettings(true);
    },
    [selectSettings],
  );

  // Échap : efface la recherche, puis quitte les paramètres (la vue précédente revient).
  useEffect(() => {
    if (!showSettings) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.defaultPrevented) return;
      if (settingsQuery !== "") setSettingsQuery("");
      else setShowSettings(false);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [showSettings, settingsQuery]);

  // Navigation pour la palette de commandes et le mission control.
  const nav = useMemo<PaletteNav>(() => {
    const reset = () => {
      setShowSettings(false);
      setShowBench(false);
      setShowClis(false);
      setShowMission(false);
      setShowSkills(false);
      setShowSavings(false);
    };
    return {
      home: () => {
        reset();
        setHome(true);
      },
      mission: () => {
        reset();
        setShowMission(true);
      },
      bench: () => {
        reset();
        setShowBench(true);
      },
      skills: () => {
        reset();
        setShowSkills(true);
      },
      settings: () => {
        setSettingsSection(null);
        setShowSettings(true);
      },
      project: (id: number) => {
        const p = projectsRes.peek("all").data?.find((x) => x.id === id);
        if (p === undefined) return;
        reset();
        setProject(p);
        setHome(false);
      },
    };
  }, []);

  // Clic sur une notification Windows (bouton « Ouvrir » ou corps) : la demande de l'agent.
  useEffect(() => {
    const un = listen<{ projectId: number }>("open-ask", (e) => {
      setOnboardingOpen(false);
      nav.project(e.payload.projectId);
    });
    return () => void un.then((fn) => fn());
  }, [nav]);

  useEffect(() => registerSkillsNav(nav.skills), [nav]);

  const onAgentsChanged = useCallback(() => setAgentsVersion((n) => n + 1), []);

  const currentId = sessions.some((s) => s.sessionId === activeId)
    ? activeId
    : (sessions[sessions.length - 1]?.sessionId ?? null);

  return (
    <div className="app">
      {showSettings ? (
        <SettingsNav
          category={settingsCat}
          query={settingsQuery}
          onQuery={setSettingsQuery}
          onSelect={selectSettings}
          onBack={() => setShowSettings(false)}
        />
      ) : (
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
            aria-pressed={home && !showSettings && !showBench && !showClis && !showMission && !showSkills}
            onClick={() => {
              setHome(true);
              setShowSettings(false);
              setShowBench(false);
              setShowClis(false);
              setShowMission(false);
              setShowSkills(false);
              setShowSavings(false);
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
              setShowMission(false);
              setShowSkills(false);
              setShowSavings(false);
            }}
          >
            <FlaskConical size={14} aria-hidden="true" /> {t("nav.bench")}
          </button>
          <button
            type="button"
            className="nav-btn nav-btn--top"
            aria-pressed={showMission && !showSettings}
            aria-keyshortcuts="Control+M"
            data-testid="nav-mission"
            onClick={nav.mission}
          >
            <LayoutGrid size={14} aria-hidden="true" /> {t("nav.mission")}
          </button>
          <button
            type="button"
            className="nav-btn nav-btn--top"
            aria-pressed={showSkills && !showSettings}
            data-testid="nav-skills"
            onClick={nav.skills}
          >
            <Library size={14} aria-hidden="true" /> {t("nav.skills")}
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
              setShowMission(false);
              setShowSkills(false);
              setShowSavings(false);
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
              setShowSettings(true);
            }}
          >
            <SettingsIcon size={14} aria-hidden="true" /> {t("settings.open")}
          </button>
        </footer>
      </aside>
      )}
      <main className="main">
        <DemoBar
          onQuit={() => {
            setProject(null);
            setHome(true);
          }}
        />
        <div className="main-top">
          {showOnboarding ? (
            <Onboarding
              onClose={() => setOnboardingOpen(false)}
              onOpenProject={(p) => {
                setProject(p);
                setHome(false);
              }}
              onOpenTerminal={setActiveId}
              onDemoStarted={(id) => nav.project(id)}
            />
          ) : showSettings ? (
            <SettingsView
              category={settingsCat}
              section={settingsSection}
              onOnboarding={() => {
                setShowSettings(false);
                setOnboardingOpen(true);
              }}
              onDemoChanged={(id) => {
                if (id === null) {
                  setProject(null);
                  setHome(true);
                } else {
                  setShowSettings(false);
                  nav.project(id);
                }
              }}
            />
          ) : showSavings ? (
            <Savings onClose={() => setShowSavings(false)} />
          ) : showMission ? (
            <MissionControl onOpenTerminal={setActiveId} onOpenProject={nav.project} />
          ) : showSkills ? (
            <Skills currentProjectId={project?.id ?? null} />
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
              onOpenSettings={() => openSettingsAt("set-clis")}
            />
          )}
        </div>
        <TerminalPanel sessions={sessions} activeId={currentId} onSelect={setActiveId} onClose={closeSession} closing={closing} />
      </main>
      <CommandPalette project={project} nav={nav} onOpenTerminal={setActiveId} />
      <StatusBar
        sessions={sessions}
        onOpenCliSettings={() => openSettingsAt("set-clis")}
        onOpenSavings={() => {
          setShowSettings(false);
          setShowSavings(true);
        }}
      />
    </div>
  );
}

export default App;
