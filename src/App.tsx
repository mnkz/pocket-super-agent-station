import { useCallback, useEffect, useMemo, useRef, useState, type CSSProperties } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import psasMark from "./assets/psas-mark.svg";
import { FolderGit2, LayoutDashboard, Library, Settings as SettingsIcon } from "lucide-react";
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
import ProjectTabs, { PROJECT_TABS, type ProjectTab } from "./components/ProjectTabs";
import ShortcutsHelp from "./components/ShortcutsHelp";
import { useShortcuts } from "./shortcuts";
import "./nav.css";
import CliView from "./components/CliView";
import Skills from "./components/Skills";
import { registerProjectNav, registerSkillsNav } from "./hooks/skills";
import ActivityGraph from "./components/ActivityGraph";
import TerminalPanel from "./components/TerminalPanel";
import { useSessions } from "./hooks/useSessions";
import { errMsg } from "./hooks/resource";
import { projectsRes, settingsRes } from "./hooks/data";
import MissionControl from "./components/MissionControl";
import RecipesSection from "./components/RecipesSection";
import CommandPalette, { type PaletteNav } from "./components/CommandPalette";
import { listenUsage } from "./hooks/usage";
import { listenLive } from "./hooks/live";
import { listenPreviews } from "./hooks/preview";
import { listenAlerts } from "./hooks/alerts";
import { listenBench } from "./hooks/bench";
import AlertsBell from "./components/AlertsBell";
import TitleBar from "./components/TitleBar";
import Onboarding from "./components/Onboarding";
import { DemoBar } from "./components/DemoBar";
import { demoRes, listenDemo } from "./hooks/demo";
import { listen } from "@tauri-apps/api/event";
import { useToast } from "./hooks/useToast";
import Splitter, { usePaneSize } from "./components/Splitter";

const SIDEBAR_RAIL = 56;
const SIDEBAR_MIN = 200;
/** Sous ce seuil, le glissé replie la barre latérale en icônes. */
const SIDEBAR_SNAP = 130;

function snapSidebar(v: number, prev: number): number {
  if (v >= SIDEBAR_SNAP) return Math.max(SIDEBAR_MIN, v);
  // Clavier : un pas depuis le rail redéplie la barre.
  if (prev === SIDEBAR_RAIL && v > prev && v - prev <= 16) return SIDEBAR_MIN;
  return SIDEBAR_RAIL;
}

function App() {
  const { t, i18n } = useTranslation();
  const [version, setVersion] = useState<string>("");
  const sidebarPane = usePaneSize("sidebar", 280, SIDEBAR_RAIL, () => Math.min(480, Math.floor(window.innerWidth * 0.5)));
  const railed = sidebarPane.size <= SIDEBAR_RAIL;
  const toast = useToast();
  const sessions = useSessions();
  const [closing, setClosing] = useState<ReadonlySet<number>>(new Set());
  const [project, setProject] = useState<Project | null>(null);
  const [activeId, setActiveId] = useState<number | null>(null);
  const [agentsVersion, setAgentsVersion] = useState<number>(0);
  // Quatre sections : tableau de bord, projets, skills (paramètres en surcouche).
  const [section, setSection] = useState<"home" | "projects" | "skills">("home");
  const [projectTab, setProjectTab] = useState<ProjectTab>("agents");
  const [showSettings, setShowSettings] = useState<boolean>(false);
  const [showClis, setShowClis] = useState<boolean>(false);
  const home = section === "home";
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
    const go = (next: "home" | "projects" | "skills", tab?: ProjectTab) => {
      setShowSettings(false);
      setShowClis(false);
      setSection(next);
      if (tab !== undefined) setProjectTab(tab);
      setShowSavings(false);
    };
    return {
      home: () => go("home"),
      mission: () => go("projects", "missions"),
      bench: () => {
        selectSettings("proofs", null);
        setShowSettings(true);
      },
      skills: () => go("skills"),
      settings: () => {
        setSettingsSection(null);
        setShowSettings(true);
      },
      project: (id: number) => {
        const p = projectsRes.peek("all").data?.find((x) => x.id === id);
        if (p === undefined) return;
        go("projects", "agents");
        setProject(p);
      },
    };
  }, [selectSettings]);

  // Clic sur une notification Windows (bouton « Ouvrir » ou corps) : la demande de l'agent.
  useEffect(() => {
    const un = listen<{ projectId: number }>("open-ask", (e) => {
      setOnboardingOpen(false);
      nav.project(e.payload.projectId);
    });
    return () => void un.then((fn) => fn());
  }, [nav]);

  // Raccourcis clavier globaux (voir shortcuts.ts) : ceux qui n'ont pas de sens ici renvoient false.
  const lastSidebar = useRef<number>(280);
  const projectView = !showSettings && !showSavings && !showOnboarding && section === "projects";
  const stepProject = (step: number): boolean => {
    const list = projectsRes.peek("all").data ?? [];
    if (showSettings || list.length === 0) return false;
    const i = list.findIndex((p) => p.id === project?.id);
    const next = list[(i + step + list.length) % list.length];
    if (next === undefined) return false;
    setProject(next);
    return true;
  };
  useShortcuts({
    toggleSidebar: () => {
      if (showSettings) return false;
      if (railed) sidebarPane.commit(lastSidebar.current);
      else {
        lastSidebar.current = sidebarPane.size;
        sidebarPane.commit(SIDEBAR_RAIL);
      }
      return true;
    },
    settings: () => {
      if (showSettings) return false;
      nav.settings();
      return true;
    },
    projectTab: (e) => {
      const n = /^(Digit|Numpad)([1-9])$/.exec(e.code)?.[2] ?? e.key;
      const target = PROJECT_TABS[Number(n) - 1];
      if (!projectView || target === undefined) return false;
      setProjectTab(target);
      return true;
    },
    prevProject: () => stepProject(-1),
    nextProject: () => stepProject(1),
  });

  useEffect(() => registerSkillsNav(nav.skills), [nav]);
  useEffect(() => registerProjectNav(nav.project), [nav]);

  const onAgentsChanged = useCallback(() => setAgentsVersion((n) => n + 1), []);

  const currentId = sessions.some((s) => s.sessionId === activeId)
    ? activeId
    : (sessions[sessions.length - 1]?.sessionId ?? null);

  return (
    <div
      className={railed ? "app app--rail" : "app"}
      style={{ "--sidebar-w": `${sidebarPane.size}px` } as CSSProperties}
    >
      <TitleBar />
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
        <Splitter pane={sidebarPane} orientation="vertical" label={t("panes.sidebar")} transform={snapSidebar} />
        <header className="brand">
          <img className="brand-mark" src={psasMark} alt="" width={20} height={20} aria-hidden="true" />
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
            aria-pressed={home && !showSettings && !showSavings}
            data-testid="nav-home"
            onClick={nav.home}
          >
            <LayoutDashboard size={14} aria-hidden="true" /> {t("nav.home")}
          </button>
          <button
            type="button"
            className="nav-btn nav-btn--top"
            aria-pressed={section === "projects" && !showSettings && !showSavings}
            aria-keyshortcuts="Control+M"
            title={t("nav.projectsHint")}
            data-testid="nav-projects"
            onClick={() => {
              setShowSettings(false);
              setShowClis(false);
              setSection("projects");
              setShowSavings(false);
            }}
          >
            <FolderGit2 size={14} aria-hidden="true" /> {t("nav.projects")}
          </button>
          <button
            type="button"
            className="nav-btn nav-btn--top"
            aria-pressed={section === "skills" && !showSettings && !showSavings}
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
              setShowSettings(false);
              setShowClis(false);
              setSection("projects");
              setShowSavings(false);
            }}
            active={section === "projects" && !showSavings}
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
            <SettingsIcon size={14} aria-hidden="true" /> {t("nav.settings")}
          </button>
        </footer>
      </aside>
      )}
      <main className="main">
        <DemoBar
          onQuit={() => {
            setProject(null);
            setSection("home");
          }}
        />
        <div className="main-top">
          {showOnboarding ? (
            <Onboarding
              onClose={() => setOnboardingOpen(false)}
              onOpenProject={(p) => {
                setProject(p);
                setSection("projects");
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
                  setSection("home");
                } else {
                  setShowSettings(false);
                  nav.project(id);
                }
              }}
            />
          ) : showSavings ? (
            <Savings onClose={() => setShowSavings(false)} />
          ) : section === "skills" ? (
            <Skills currentProjectId={project?.id ?? null} />
          ) : home && showClis ? (
            <CliView />
          ) : home ? (
            <Dashboard
              onOpenClis={() => setShowClis(true)}
              onOpenProject={(p) => {
                setProject(p);
                setSection("projects");
              }}
            />
          ) : (
            <div className="proj-view">
              <ProjectTabs tab={projectTab} onTab={setProjectTab} />
              <div className="proj-body">
                {projectTab === "missions" ? (
                  <>
                    {project && <RecipesSection projectId={project.id} onOpenTerminal={setActiveId} />}
                    <MissionControl onOpenTerminal={setActiveId} onOpenProject={nav.project} />
                  </>
                ) : (
                  <ActivityGraph key={project?.id ?? 0} project={project} agentsVersion={agentsVersion}
                    tab={projectTab}
                    onOpenTerminal={setActiveId}
                    onOpenSettings={() => openSettingsAt("set-clis")}
                  />
                )}
              </div>
            </div>
          )}
        </div>
        <TerminalPanel sessions={sessions} activeId={currentId} onSelect={setActiveId} onClose={closeSession} closing={closing}
          hidden={!showOnboarding && (showSettings || showSavings || section === "skills" || home)} />
      </main>
      <CommandPalette project={project} nav={nav} onOpenTerminal={setActiveId} />
      <ShortcutsHelp />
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
