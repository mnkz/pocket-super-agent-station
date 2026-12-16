import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { createResource } from "./resource";
import { quotaRes } from "./usage";

export interface Project {
  id: number;
  name: string;
  path: string;
  addedAt: number;
}

export interface Agent {
  id: number;
  projectId: number;
  name: string;
  cliId: string | null;
  branch: string;
  baseBranch: string;
  worktreePath: string;
  createdAt: number;
  profileId: number | null;
  /** Orchestrateur qui a créé cet agent (serveur MCP). */
  parentAgentId: number | null;
  /** Niveau de modèle choisi par le routage (profil en `auto`), sinon `null`. */
  tier: "light" | "standard" | "heavy" | null;
  /** Agent dont celui-ci relit le travail (revue croisée), sinon `null`. */
  reviewOf: number | null;
  /** Relecteur : `waiting` (attend la fin de l'auteur) ou `cancelled`, sinon `null`. */
  reviewState: "waiting" | "cancelled" | null;
  /** Dernière session : en cours, terminée, ou interrompue par un arrêt de l'app ; `null` si jamais lancé. */
  sessionState: "running" | "exited" | "interrupted" | null;
  /** La CLI reprend sa conversation ; sinon la reprise relance avec un brief court. */
  resumeNative: boolean;
  /** Code de sortie de la dernière session terminée (conservé après fermeture de l'onglet) ; `null` si inconnu. */
  sessionExit: number | null;
}

export type AuthState = "connected" | "disconnected" | "unknown";

export interface CliInfo {
  id: string;
  name: string;
  installed: boolean;
  path: string | null;
  version: string | null;
  auth: AuthState;
  enabled: boolean;
  customPath: string | null;
  /** Code d'erreur du chemin personnalisé. */
  pathError: "notFound" | null;
}

/** Une CLI peut lancer un agent si elle est activée et installée. */
export const launchable = (c: CliInfo): boolean => c.enabled && c.installed;

export type LanguageSetting = "system" | "fr" | "en";

export interface CliSetting {
  enabled: boolean;
  customPath: string | null;
}

export type BudgetUnit = "tokens" | "usd";

export interface Budget {
  unit: BudgetUnit;
  fiveHour: number | null;
  week: number | null;
}

export interface Notifications {
  sessionEnd: boolean;
  waiting: boolean;
  drift: boolean;
  waitingSeconds: number;
  driftTokensPer10Min: number;
  /** Notification Windows à boutons pour répondre à une demande d'agent. */
  toastActions: boolean;
}

export interface Settings {
  language: LanguageSetting;
  defaultCliId: string | null;
  clis: Record<string, CliSetting>;
  budgets: Record<string, Budget>;
  /** Quota hebdo de référence par CLI (en $ estimés) ; absent = valeur par défaut, 0 = désactivé. */
  referenceWeekUsd: Record<string, number>;
  notifications: Notifications;
  /** Modèle par CLI et par niveau ; chaîne vide = modèle par défaut de la CLI. */
  routing: Record<string, Record<"light" | "standard" | "heavy", string>>;
  /** Télémétrie locale : variables OpenTelemetry (métriques seulement) dans les terminaux claude. */
  telemetry: { injectOtel: boolean };
  /** Compacteur de sorties d'outils (désactivé par défaut). */
  compact: { enabled: boolean; thresholdBytes: number };
  /** Reprend seuls les agents interrompus au démarrage. */
  autoResume: boolean;
  /** Mises à jour : ne pas vérifier, prévenir (défaut) ou installer seul. */
  updateMode: UpdateMode;
  /** La prise en main a été faite ou passée. */
  onboardingDone: boolean;
  /** Dossier de travail et de cache du banc ; vide : dossier de données de l'application. */
  benchWorkDir: string | null;
}

export interface SettingsPatch {
  language?: LanguageSetting;
  defaultCliId?: string | null;
  clis?: Record<string, Partial<CliSetting>>;
  /** `null` retire le budget d'un CLI. */
  budgets?: Record<string, Partial<Budget> | null>;
  /** `null` rétablit la valeur par défaut. */
  referenceWeekUsd?: Record<string, number | null>;
  notifications?: Partial<Notifications>;
  routing?: Record<string, Partial<Record<"light" | "standard" | "heavy", string>>>;
  telemetry?: { injectOtel?: boolean };
  compact?: { enabled?: boolean; thresholdBytes?: number };
  autoResume?: boolean;
  updateMode?: UpdateMode;
  onboardingDone?: boolean;
  benchWorkDir?: string | null;
}

export interface SessionInfo {
  sessionId: number;
  projectId: number;
  agentId: number | null;
  cliId: string | null;
  status: "running" | "exited";
  exitCode: number | null;
  startedAt: number;
  /** Arrêtée volontairement (stop_agent ou utilisateur). */
  stopped: boolean;
  /** Raison de l'arrêt volontaire (`budget`). */
  stopReason: string | null;
  /** L'écran de confiance de la CLI attend la décision de l'utilisateur. */
  trustPending: boolean;
}

/** Liste des projets (clé unique). */
export const projectsRes = createResource<"all", Project[]>(() => invoke<Project[]>("list_projects"));

/** Agents d'un projet, par identifiant de projet. */
export const agentsRes = createResource<number, Agent[]>((projectId) =>
  invoke<Agent[]>("list_agents", { projectId }),
);

/** CLI détectées : le cache Rust au premier appel, une vraie détection au rechargement. */
export const clisRes = createResource<"all", CliInfo[]>((_k, force) =>
  invoke<CliInfo[]>("detect_clis", { refresh: force }),
);

/** Sessions de terminal, rechargées à chaque événement `sessions-changed`. */
export const sessionsRes = createResource<"all", SessionInfo[]>(() =>
  invoke<SessionInfo[]>("list_sessions"),
);

let sessionsListening = false;
export function listenSessions(): void {
  if (sessionsListening) return;
  sessionsListening = true;
  void listen("sessions-changed", () => {
    void sessionsRes.reload("all");
  });
  // Agents retirés ou ajoutés côté Rust (clôture, ménage) : la liste du projet se recharge partout.
  void listen<number>("agents-changed", (e) => {
    void agentsRes.reload(e.payload);
    void sessionsRes.reload("all");
  });
}

/** Réglages persistés en Rust. */
export const settingsRes = createResource<"all", Settings>(() => invoke<Settings>("get_settings"));

/** Enregistre un patch ; recharge la détection des CLI si leurs réglages changent. */
export async function updateSettings(patch: SettingsPatch): Promise<Settings> {
  const next = await invoke<Settings>("update_settings", { patch });
  settingsRes.set("all", next);
  if (patch.clis !== undefined) await clisRes.reload("all");
  if (patch.budgets !== undefined) await quotaRes.reload("all");  return next;
}

export type UpdateMode = "off" | "notify" | "auto";

interface UpdateInfo {
  version: string;
  current: string;
  notes: string | null;
}

/** État de la mise à jour, calculé et diffusé par Rust (événement `update-state`). */
export type UpdateStatus =
  | { status: "disabled" }
  | { status: "upToDate" }
  | ({ status: "available" } & UpdateInfo)
  | ({ status: "downloading"; percent: number } & UpdateInfo)
  | ({ status: "ready" } & UpdateInfo)
  | { status: "error"; message: string };
