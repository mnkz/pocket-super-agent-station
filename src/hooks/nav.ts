import { createContext, useContext, type Dispatch } from "react";
import type { ProjectTab } from "../components/ProjectTabs";
import type { ProjectSection } from "../components/ProjectSettings";
import type { AgentTab } from "../components/AgentSpace";
import type { UsageSection } from "../components/UsageHub";
import type { DecisionFocus } from "./decisions";
import { SETTINGS_CAT_STORAGE_KEY, isCategoryId, type SettingsCategoryId } from "../components/SettingsNav";

/** Zones de premier niveau. « settings » est une surcouche : `returnZone` dit où revenir. */
export type Zone = "cockpit" | "project" | "library" | "usage" | "settings";
export type MainZone = Exclude<Zone, "settings">;

/** Unique source de vérité de la navigation : un seul écran visible à la fois. */
export interface NavState {
  zone: Zone;
  /** Zone affichée quand on quitte les paramètres. */
  returnZone: MainZone;
  projectId: number | null;
  projectTab: ProjectTab;
  /** Section ouverte dans l'onglet Réglages du projet. */
  projectSection: ProjectSection;
  /** Section ouverte dans la page Consommation. */
  usageSection: UsageSection;
  /** Session de terminal choisie par l'utilisateur. */
  sessionId: number | null;
  /** Station sélectionnée (null tant que les stations n'existent pas). */
  stationId: number | null;
  /** Agent sélectionné dans l'espace agent (null : l'orchestrateur). */
  agentId: number | null;
  /** Onglet de l'espace agent. */
  drawerTab: AgentTab;
  /** Décision à mettre en avant dans l'onglet Demande (notification, cloche). */
  decisionFocus: DecisionFocus | null;
  settingsCat: SettingsCategoryId;
  settingsBlock: string | null;
  settingsQuery: string;
  onboardingOpen: boolean;
}

export type NavAction =
  | { type: "cockpit" }
  | { type: "library" }
  | { type: "usage"; section?: UsageSection }
  /** Ouvre la zone Projet ; `id`, `tab` et `section` ne changent que s'ils sont donnés. */
  | { type: "project"; id?: number; tab?: ProjectTab; section?: ProjectSection }
  /** Ouvre l'onglet Demande d'un projet et met une décision en avant (`messageId` null : la première). */
  | { type: "decision"; projectId: number; messageId: number | null }
  | { type: "select-project"; id: number | null }
  | { type: "project-tab"; tab: ProjectTab }
  | { type: "project-section"; section: ProjectSection }
  | { type: "session"; id: number }
  /** Ouvre le tiroir d'un agent (`agentId` null : le ferme) ; l'onglet ne change que s'il est donné. */
  | { type: "drawer"; agentId: number | null; tab?: AgentTab }
  | { type: "drawer-tab"; tab: AgentTab }
  /** Ouvre l'espace d'une station (au centre) : désélectionne l'agent ; l'onglet par défaut est le chat. */
  | { type: "open-station"; projectId: number; stationId: number; tab?: ProjectTab }
  /** Point d'entrée unique pour ouvrir un agent : zone Projet, projet, station et tiroir ; l'onglet du projet ne change que s'il est donné. */
  | { type: "open-agent"; projectId: number; agentId: number; stationId?: number | null; tab?: AgentTab; projectTab?: ProjectTab }
  | { type: "settings"; cat?: SettingsCategoryId; block?: string | null }
  | { type: "settings-select"; cat: SettingsCategoryId; block: string | null }
  | { type: "settings-query"; query: string }
  | { type: "back" }
  | { type: "onboarding"; open: boolean }
  /** Sortie de la démo : plus de projet, retour au cockpit (les paramètres restent ouverts). */
  | { type: "quit-demo" };

export function initialNav(): NavState {
  const saved = localStorage.getItem(SETTINGS_CAT_STORAGE_KEY);
  return {
    zone: "cockpit",
    returnZone: "cockpit",
    projectId: null,
    projectTab: "request",
    projectSection: "skills",
    usageSection: "savings",
    sessionId: null,
    stationId: null,
    agentId: null,
    drawerTab: "chat",
    decisionFocus: null,
    settingsCat: isCategoryId(saved) ? saved : "general",
    settingsBlock: null,
    settingsQuery: "",
    onboardingOpen: false,
  };
}

/** Va dans une zone principale : ferme les paramètres et la prise en main. */
function enter(s: NavState, zone: MainZone): NavState {
  return { ...s, zone, returnZone: zone, onboardingOpen: false };
}

export function navReducer(s: NavState, a: NavAction): NavState {
  switch (a.type) {
    case "cockpit":
      return enter(s, "cockpit");
    case "library":
      return enter(s, "library");
    case "usage":
      return { ...enter(s, "usage"), usageSection: a.section ?? s.usageSection };
    case "project":
      return {
        ...enter(s, "project"),
        projectId: a.id ?? s.projectId,
        agentId: a.id !== undefined && a.id !== s.projectId ? null : s.agentId,
        projectTab: a.tab ?? s.projectTab,
        projectSection: a.section ?? s.projectSection,
      };
    case "decision":
      return {
        ...enter(s, "project"),
        projectId: a.projectId,
        agentId: a.projectId !== s.projectId ? null : s.agentId,
        projectTab: "request",
        decisionFocus: { seq: (s.decisionFocus?.seq ?? 0) + 1, messageId: a.messageId },
      };
    case "select-project":
      if (a.id === s.projectId) return s;
      return { ...s, projectId: a.id, agentId: a.id === s.projectId ? s.agentId : null };
    case "project-tab":
      return { ...s, projectTab: a.tab };
    case "project-section":
      return { ...s, projectSection: a.section };
    case "session":
      return { ...s, sessionId: a.id };
    case "drawer":
      return { ...s, agentId: a.agentId, drawerTab: a.tab ?? s.drawerTab };
    case "open-agent":
      return {
        ...enter(s, "project"),
        projectId: a.projectId,
        stationId: a.stationId ?? null,
        agentId: a.agentId,
        drawerTab: a.tab ?? s.drawerTab,
        projectTab: a.projectTab ?? s.projectTab,
      };
    case "open-station":
      return {
        ...enter(s, "project"),
        projectId: a.projectId,
        stationId: a.stationId,
        agentId: null,
        drawerTab: "chat",
        projectTab: a.tab ?? "chat",
      };
    case "drawer-tab":
      return { ...s, drawerTab: a.tab };
    case "settings": {
      const returnZone = s.zone === "settings" ? s.returnZone : s.zone;
      return {
        ...s,
        zone: "settings",
        returnZone,
        settingsCat: a.cat ?? s.settingsCat,
        settingsBlock: a.block ?? null,
        onboardingOpen: false,
      };
    }
    case "settings-select":
      return { ...s, settingsCat: a.cat, settingsBlock: a.block };
    case "settings-query":
      return { ...s, settingsQuery: a.query };
    case "back":
      return { ...s, zone: s.returnZone };
    case "onboarding":
      return s.zone === "settings" ? { ...s, zone: s.returnZone, onboardingOpen: a.open } : { ...s, onboardingOpen: a.open };
    case "quit-demo":
      return s.zone === "settings"
        ? { ...s, projectId: null, agentId: null, returnZone: "cockpit" }
        : { ...enter(s, "cockpit"), projectId: null, agentId: null };
  }
}

/** Ouvre un agent (voir l'action « open-agent »). */
export type OpenAgent = (projectId: number, agentId: number, opts?: { tab?: AgentTab; projectTab?: ProjectTab; stationId?: number | null }) => void;

export interface NavApi {
  state: NavState;
  dispatch: Dispatch<NavAction>;
  openAgent: OpenAgent;
}

export const NavContext = createContext<NavApi | null>(null);

export function useNav(): NavApi {
  const v = useContext(NavContext);
  if (v === null) throw new Error("useNav hors de NavContext");
  return v;
}
