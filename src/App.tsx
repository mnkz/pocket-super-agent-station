import { useCallback, useEffect, useMemo, useReducer, useRef, useState, type CSSProperties } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import psasMark from "./assets/psas-mark.svg";
import { Gauge, LayoutDashboard, Library, Settings as SettingsIcon } from "lucide-react";
import { LANG_STORAGE_KEY, resolveLanguage } from "./i18n";
import Projects from "./components/Projects";
import StatusBar from "./components/StatusBar";
import SettingsView from "./components/Settings";
import { useAdvanced } from "./hooks/advanced";
import SettingsNav, { SETTINGS_CAT_STORAGE_KEY, categoryOfBlock } from "./components/SettingsNav";
import Dashboard from "./components/Dashboard";
import { PROJECT_TABS } from "./components/ProjectTabs";
import ShortcutsHelp from "./components/ShortcutsHelp";
import { useShortcuts } from "./shortcuts";
import "./nav.css";
import Skills from "./components/Skills";
import { registerProjectNav, registerSkillsNav } from "./hooks/skills";
import ActivityGraph from "./components/ActivityGraph";
import TerminalPanel from "./components/TerminalPanel";
import type { AgentTab } from "./components/AgentSpace";
import { useSessions } from "./hooks/useSessions";
import { errMsg } from "./hooks/resource";
import { projectsRes, settingsRes } from "./hooks/data";
import { initialNav, navReducer, NavContext, type NavApi, type OpenAgent } from "./hooks/nav";
import UsageHub from "./components/UsageHub";
import MissionControl from "./components/MissionControl";
import CommandPalette, { type PaletteNav } from "./components/CommandPalette";
import { listenUsage } from "./hooks/usage";
import { listenLive } from "./hooks/live";
import { listenPreviews } from "./hooks/preview";
import { listenAlerts, type Alert } from "./hooks/alerts";
import { missionRes } from "./hooks/mission";
import { useDecisionsLive } from "./hooks/decisions";
import { listenBench } from "./hooks/bench";
import AlertsBell from "./components/AlertsBell";
import { ContextMenuHost } from "./components/ContextMenu";
import DiscardDialog from "./components/DiscardDialog";
import ConfirmDialog from "./components/ConfirmDialog";
import NewStationDialog from "./components/NewStationDialog";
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
  const [nav0, dispatch] = useReducer(navReducer, undefined, initialNav);
  const advanced = useAdvanced();
  useDecisionsLive();
  const { zone, projectTab, sessionId: activeId, onboardingOpen } = nav0;
  const showSettings = zone === "settings";
  // Emplacement du terminal dans l'espace agent (onglet Terminal), sinon null.
  const [termDock, setTermDock] = useState<HTMLElement | null>(null);
  const onDrawer = useCallback((agentId: number | null, tab?: AgentTab) => dispatch({ type: "drawer", agentId, tab }), []);
  const openAgent = useCallback<OpenAgent>(
    (projectId, agentId, opts) => dispatch({ type: "open-agent", projectId, agentId, ...opts }),
    [],
  );
  const navApi = useMemo<NavApi>(() => ({ state: nav0, dispatch, openAgent }), [nav0, openAgent]);
  const [agentsVersion, setAgentsVersion] = useState<number>(0);
  const settingsData = settingsRes.use("all").data;
  const language = settingsData?.language;
  const projectsData = projectsRes.use("all").data;
  const project = projectsData?.find((p) => p.id === nav0.projectId) ?? null;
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

  useEffect(() => {
    localStorage.setItem(SETTINGS_CAT_STORAGE_KEY, nav0.settingsCat);
  }, [nav0.settingsCat]);

  const openSettingsAt = useCallback((block: string) => {
    const cat = categoryOfBlock(block);
    dispatch({ type: "settings", cat: cat ?? undefined, block: cat !== null ? block : null });
  }, []);

  // Échap : efface la recherche, puis quitte les paramètres (la vue précédente revient).
  useEffect(() => {
    if (!showSettings) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.defaultPrevented) return;
      if (nav0.settingsQuery !== "") dispatch({ type: "settings-query", query: "" });
      else dispatch({ type: "back" });
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [showSettings, nav0.settingsQuery]);

  const setActiveId = useCallback((id: number) => dispatch({ type: "session", id }), []);
  // Ouvre une session dans l'onglet Terminal de l'espace agent (le terminal n'a plus d'autre emplacement).
  const openTerminal = useCallback(
    (id: number) => {
      const s = sessions.find((x) => x.sessionId === id);
      dispatch({ type: "session", id });
      dispatch({ type: "project", id: s?.projectId });
      dispatch({ type: "drawer", agentId: s?.agentId ?? null, tab: "terminal" });
    },
    [sessions],
  );

  // Navigation pour la palette de commandes et le mission control.
  const nav = useMemo<PaletteNav>(
    () => ({
      home: () => dispatch({ type: "cockpit" }),
      // Mission control est dans le cockpit, sous le tableau de bord : on y fait défiler la vue.
      mission: () => {
        dispatch({ type: "cockpit" });
        window.setTimeout(() => document.querySelector("[data-testid=mission-control]")?.scrollIntoView(), 50);
      },
      bench: () => dispatch({ type: "usage", section: "proofs" }),
      skills: () => dispatch({ type: "library" }),
      usage: (section) => dispatch({ type: "usage", section }),
      settings: (cat, block) => dispatch({ type: "settings", cat, block }),
      project: (id, where) => {
        if (projectsRes.peek("all").data?.some((x) => x.id === id) !== true) return;
        dispatch({ type: "project", id, tab: where?.tab ?? "request", section: where?.section });
      },
    }),
    [],
  );

  // Clic sur une notification Windows (bouton « Ouvrir » ou corps) : la demande de l'agent.
  useEffect(() => {
    const un = listen<{ projectId: number; messageId: number }>("open-ask", (e) => {
      dispatch({ type: "decision", projectId: e.payload.projectId, messageId: e.payload.messageId });
    });
    return () => void un.then((fn) => fn());
  }, []);

  // Cloche : une alerte qui porte sur une décision ouvre directement la carte (projet, onglet Demande, défilement).
  const openAlert = useCallback((a: Alert) => {
    const agent = missionRes.peek("all").data?.agents.find((x) => x.id === a.agentId);
    if (agent === undefined) return;
    if (agent.ask === null) {
      openAgent(agent.projectId, agent.id);
      return;
    }
    dispatch({ type: "decision", projectId: agent.projectId, messageId: agent.ask.messageId });
  }, [openAgent]);

  // Raccourcis clavier globaux (voir shortcuts.ts) : ceux qui n'ont pas de sens ici renvoient false.
  const lastSidebar = useRef<number>(280);
  const projectView = !showOnboarding && zone === "project";
  const stepProject = (step: number): boolean => {
    const list = projectsRes.peek("all").data ?? [];
    if (showSettings || list.length === 0) return false;
    const i = list.findIndex((p) => p.id === project?.id);
    const next = list[(i + step + list.length) % list.length];
    if (next === undefined) return false;
    dispatch({ type: "select-project", id: next.id });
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
      dispatch({ type: "project-tab", tab: target });
      return true;
    },
    toggleTerminal: () => {
      if (!projectView) return false;
      dispatch({ type: "drawer", agentId: nav0.agentId, tab: nav0.drawerTab === "terminal" ? "chat" : "terminal" });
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
    <NavContext.Provider value={navApi}>
    <div
      className={railed ? "app app--rail" : "app"}
      style={{ "--sidebar-w": `${sidebarPane.size}px` } as CSSProperties}
    >
      <TitleBar />
      <ContextMenuHost />
      <DiscardDialog />
      <ConfirmDialog />
      <NewStationDialog projectId={nav0.projectId} />
      {showSettings ? (
        <SettingsNav
          advanced={advanced}
          category={nav0.settingsCat}
          query={nav0.settingsQuery}
          onQuery={(query) => dispatch({ type: "settings-query", query })}
          onSelect={(cat, block) => dispatch({ type: "settings-select", cat, block })}
          onBack={() => dispatch({ type: "back" })}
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
          <AlertsBell onOpen={openAlert} />
        </header>
        <div className="sidebar-scroll">
          <button
            type="button"
            className="nav-btn nav-btn--top"
            aria-pressed={zone === "cockpit"}
            data-testid="nav-home"
            onClick={nav.home}
          >
            <LayoutDashboard size={14} aria-hidden="true" /> {t("nav.home")}
          </button>
          <button
            type="button"
            className="nav-btn nav-btn--top"
            aria-pressed={zone === "library"}
            data-testid="nav-skills"
            onClick={nav.skills}
          >
            <Library size={14} aria-hidden="true" /> {t("nav.skills")}
          </button>
          <button
            type="button"
            className="nav-btn nav-btn--top"
            aria-pressed={zone === "usage"}
            data-testid="nav-usage"
            onClick={() => nav.usage()}
          >
            <Gauge size={14} aria-hidden="true" /> {t("nav.usage")}
          </button>
          <Projects
            sessions={sessions}
            selectedId={nav0.projectId}
            onSelect={(p) => dispatch({ type: "select-project", id: p?.id ?? null })}
            onOpen={() => dispatch({ type: "project" })}
            onBackstage={(projectId, agentId) => {
              openAgent(projectId, agentId, { tab: "backstage" });
            }}
            active={zone === "project"}
            onActivate={setActiveId}
            onAgentsChanged={onAgentsChanged}
          />
        </div>
        <footer className="sidebar-foot">
          <button
            type="button"
            className="nav-btn"
            aria-pressed={showSettings}
            onClick={() => nav.settings()}
          >
            <SettingsIcon size={14} aria-hidden="true" /> {t("nav.settings")}
          </button>
        </footer>
      </aside>
      )}
      <main className="main">
        <DemoBar
          onQuit={() => dispatch({ type: "quit-demo" })}
        />
        <div className="main-top">
          {showOnboarding ? (
            <Onboarding
              onClose={() => dispatch({ type: "onboarding", open: false })}
              onOpenProject={(p) => dispatch({ type: "project", id: p.id })}
              onOpenTerminal={openTerminal}
              onDemoStarted={(id) => nav.project(id)}
            />
          ) : showSettings ? (
            <SettingsView
              category={nav0.settingsCat}
              section={nav0.settingsBlock}
              onOnboarding={() => dispatch({ type: "onboarding", open: true })}
              onDemoChanged={(id) => {
                if (id === null) dispatch({ type: "quit-demo" });
                else nav.project(id);
              }}
            />
          ) : zone === "usage" ? (
            <UsageHub
              section={nav0.usageSection}
              onSection={(section) => dispatch({ type: "usage", section })}
              project={project}
              onOpenSettings={() => openSettingsAt("set-clis")}
            />
          ) : zone === "library" ? (
            <Skills currentProjectId={project?.id ?? null} />
          ) : zone === "cockpit" ? (
            <div className="cockpit">
              <Dashboard
                onOpenClis={() => nav.usage("clis")}
                onOpenProject={(p) => dispatch({ type: "project", id: p.id })}
              />
              <MissionControl onOpenTerminal={openTerminal} />
            </div>
          ) : (
            <div className="proj-view">
              <div className="proj-body">
                <ActivityGraph key={project?.id ?? 0} project={project} agentsVersion={agentsVersion}
                  tab={projectTab}
                  onTab={(tab) => dispatch({ type: "project-tab", tab })}
                  section={nav0.projectSection}
                  onSection={(section) => dispatch({ type: "project-section", section })}
                  onOpenTerminal={setActiveId}
                  onOpenSettings={() => openSettingsAt("set-clis")}
                  stationId={nav0.stationId}
                  agentId={nav0.agentId}
                  decisionFocus={nav0.decisionFocus}
                  drawerTab={nav0.drawerTab}
                  onDrawer={onDrawer}
                  onTermSlot={setTermDock}
                />
              </div>
            </div>
          )}
        </div>
        <TerminalPanel sessions={sessions} activeId={currentId} onSelect={setActiveId} onClose={closeSession} closing={closing}
          hidden={zone !== "project" || nav0.drawerTab !== "terminal"} dock={termDock} />
      </main>
      <CommandPalette project={project} nav={nav} onOpenTerminal={openTerminal} />
      <ShortcutsHelp />
      <StatusBar
        sessions={sessions}
        onOpenCliSettings={() => openSettingsAt("set-clis")}
        onOpenSavings={() => dispatch({ type: "usage", section: "savings" })}
      />
    </div>
    </NavContext.Provider>
  );
}

export default App;
