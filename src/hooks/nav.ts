import type { ProjectTab } from "../components/ProjectTabs";
import type { ProjectSection } from "../components/ProjectSettings";
import type { UsageSection } from "../components/UsageHub";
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
  agentId: number | null;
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
  | { type: "select-project"; id: number | null }
  | { type: "project-tab"; tab: ProjectTab }
  | { type: "project-section"; section: ProjectSection }
  | { type: "agent"; id: number }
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
    agentId: null,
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
        projectTab: a.tab ?? s.projectTab,
        projectSection: a.section ?? s.projectSection,
      };
    case "select-project":
      return { ...s, projectId: a.id };
    case "project-tab":
      return { ...s, projectTab: a.tab };
    case "project-section":
      return { ...s, projectSection: a.section };
    case "agent":
      return { ...s, agentId: a.id };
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
        ? { ...s, projectId: null, returnZone: "cockpit" }
        : { ...enter(s, "cockpit"), projectId: null };
  }
}
