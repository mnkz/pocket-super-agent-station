import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { createResource, errMsg } from "./resource";
import type { AuditItem } from "./audit";
import type { FileDiff } from "./rules";
import type { Agent } from "./data";
import { emitIntent, type TrySkill } from "./intents";

export interface LibConfig {
  enabled: boolean;
  minStars: number;
  hasToken: boolean;
}

export interface RepoInfo {
  fullName: string;
  owner: string;
  name: string;
  description: string;
  stars: number;
  /** Dernier push (ISO 8601). */
  updatedAt: string;
  htmlUrl: string;
  topics: string[];
}

/** Valeur de GitHub ou du cache local. */
export interface Cached<T> {
  value: T;
  /** Secondes epoch de la dernière récupération. */
  fetchedAt: number;
  fromCache: boolean;
  /** Réseau en échec : ancienne valeur servie. */
  stale: boolean;
}

export interface SearchResult {
  repos: RepoInfo[];
}

export interface SkillRef {
  dir: string;
  folder: string;
  /** Fichiers qui seront installés. */
  files: number;
  /** Taille de ces fichiers (octets). */
  bytes: number;
}

/** Cible saisie dans « Ajouter depuis GitHub » (analysée côté Rust). */
export interface InstallTarget {
  owner: string;
  repo: string;
  gitRef: string;
  path: string;
}

export interface InspectResult {
  skills: SkillRef[];
  truncated: boolean;
  /** Seuils au-delà desquels l'installation demande confirmation. */
  bigFiles: number;
  bigBytes: number;
}

export interface InstallProgress {
  owner: string;
  repo: string;
  bytes: number;
  total: number | null;
  files: number;
}

export interface RepoDetail {
  readme: string | null;
  skills: SkillRef[];
  truncated: boolean;
}

export interface SkillDoc {
  name: string;
  description: string;
  markdown: string;
}

export interface InstalledSkill {
  owner: string;
  repo: string;
  skill: string;
  name: string;
  description: string;
  dir: string;
  sourceDir: string;
  installedAt: number;
  activeGlobal: boolean;
  activeProjects: number[];
  skipped: number;
}

export interface InstallResult {
  skill: InstalledSkill;
  audit: AuditItem;
}

export interface ActivationResult {
  path: string;
  audit: AuditItem;
  effective: string[];
  pointer: boolean;
}

export type Scope = "global" | "project";

export const libConfigRes = createResource<"all", LibConfig>(() => invoke<LibConfig>("skills_lib_config"));
export const installedRes = createResource<"all", InstalledSkill[]>(() =>
  invoke<InstalledSkill[]>("skills_lib_installed"),
);

export const setLibConfig = async (patch: { enabled?: boolean; minStars?: number }): Promise<LibConfig> => {
  const c = await invoke<LibConfig>("skills_lib_set_config", {
    enabled: patch.enabled ?? null,
    minStars: patch.minStars ?? null,
  });
  libConfigRes.set("all", c);
  return c;
};

export const setLibToken = async (token: string | null): Promise<LibConfig> => {
  const c = await invoke<LibConfig>("skills_lib_set_token", { token });
  libConfigRes.set("all", c);
  return c;
};

export const searchRepos = (text: string, refresh: boolean): Promise<Cached<SearchResult>> =>
  invoke<Cached<SearchResult>>("skills_lib_search", { text, refresh });

export const repoDetail = (owner: string, repo: string, refresh: boolean): Promise<Cached<RepoDetail>> =>
  invoke<Cached<RepoDetail>>("skills_lib_detail", { owner, repo, refresh });

export const skillDoc = (owner: string, repo: string, dir: string): Promise<Cached<SkillDoc>> =>
  invoke<Cached<SkillDoc>>("skills_lib_skill_doc", { owner, repo, dir });

export const parseTarget = (input: string): Promise<InstallTarget> =>
  invoke<InstallTarget>("skills_lib_target", { input });

export const inspectRepo = (target: InstallTarget): Promise<InspectResult> =>
  invoke<InspectResult>("skills_lib_inspect", {
    owner: target.owner,
    repo: target.repo,
    gitRef: target.gitRef,
    path: target.path,
  });

/** Installe un ou plusieurs skills d'un dépôt (une seule archive téléchargée). */
export const installSkills = async (
  target: Pick<InstallTarget, "owner" | "repo" | "gitRef">,
  dirs: string[],
): Promise<InstallResult[]> => {
  try {
    return await invoke<InstallResult[]>("skills_lib_install", {
      owner: target.owner,
      repo: target.repo,
      gitRef: target.gitRef,
      dirs,
    });
  } finally {
    await installedRes.reload("all");
  }
};

/** Écoute la progression d'une installation ; renvoie la fonction d'arrêt. */
export const onInstallProgress = (cb: (p: InstallProgress) => void): Promise<() => void> =>
  listen<InstallProgress>("skills-lib-progress", (e) => cb(e.payload));

export const auditInstalled = (owner: string, repo: string, skill: string): Promise<AuditItem> =>
  invoke<AuditItem>("skills_lib_audit", { owner, repo, skill });

export const activateSkill = async (args: {
  owner: string;
  repo: string;
  skill: string;
  scope: Scope;
  projectId: number | null;
  confirmHigh: boolean;
  agentsPointer: boolean;
}): Promise<ActivationResult> => {
  const r = await invoke<ActivationResult>("skills_lib_activate", args);
  await installedRes.reload("all");
  return r;
};

export const deactivateSkill = async (
  owner: string,
  repo: string,
  skill: string,
  scope: Scope,
  projectId: number | null,
): Promise<boolean> => {
  const r = await invoke<boolean>("skills_lib_deactivate", { owner, repo, skill, scope, projectId });
  await installedRes.reload("all");
  return r;
};

export const removeSkill = async (owner: string, repo: string, skill: string): Promise<void> => {
  await invoke<void>("skills_lib_remove", { owner, repo, skill });
  await installedRes.reload("all");
};

// ---- Skills d'un projet (vue consolidée)

export interface ProjectLibSkill {
  owner: string;
  repo: string;
  skill: string;
  name: string;
  description: string;
  /** `library` : réglable ici ; `global` / `repo` : toujours chargée par les CLI. */
  source: "library" | "global" | "repo";
  /** Dossier de la skill sur le disque. */
  dir: string;
  /** Skill du dossier perso que l'on peut retirer. */
  removable: boolean;
  /** Colonne « Tous ». */
  all: boolean;
  /** Colonnes par profil, indépendantes de « Tous ». */
  profiles: number[];
  /** Rôles qui reçoivent la skill. */
  roles: number;
  /** Rôles qui la reçoivent sans pouvoir l'utiliser. */
  blocked: number[];
  recommended: boolean;
  agents: number;
}

export interface ProjectProfileRef {
  id: number;
  name: string;
  skillsCut: boolean;
  cliUnsupported: boolean;
}

export interface ProjectSkillsView {
  library: ProjectLibSkill[];
  profiles: ProjectProfileRef[];
  /** Aucune skill n'est encore réglée pour ce projet. */
  fresh: boolean;
}

export const projectSkillsRes = createResource<number, ProjectSkillsView>((projectId) =>
  invoke<ProjectSkillsView>("project_skills_list", { projectId }),
);

export const setProjectSkill = async (args: {
  projectId: number;
  owner: string;
  repo: string;
  skill: string;
  all: boolean;
  profiles: number[];
  confirmHigh: boolean;
}): Promise<void> => {
  try {
    await invoke<void>("project_skills_set", args);
  } finally {
    await Promise.all([projectSkillsRes.reload(args.projectId), installedRes.reload("all")]);
  }
};

/** Coche ou décoche une colonne entière (« Tous » si `profileId` est null) en un seul appel. */
export const setProjectSkillColumn = async (args: {
  projectId: number;
  skills: { owner: string; repo: string; skill: string }[];
  profileId: number | null;
  checked: boolean;
  confirmHigh: boolean;
}): Promise<void> => {
  try {
    await invoke<void>("project_skills_set_column", args);
  } finally {
    await Promise.all([projectSkillsRes.reload(args.projectId), installedRes.reload("all")]);
  }
};

/** Retire une skill de ~/.claude/skills (ou ~/.codex/skills) : elle disparaît pour tous les projets. */
export const removePersonalSkill = async (projectId: number, dir: string): Promise<void> => {
  try {
    await invoke<void>("project_skill_remove_personal", { dir });
  } finally {
    await Promise.all([projectSkillsRes.reload(projectId), installedRes.reload("all")]);
  }
};

/** Code d'erreur Rust (`RATE_LIMIT:1800`, `DISABLED`…) et son argument éventuel. */
export function libError(e: unknown): { code: string; arg: string; raw: string } {
  const raw = errMsg(e);
  const m = /^([A-Z_]+)(?::(.*))?$/s.exec(raw);
  if (m === null) return { code: "", arg: "", raw };
  return { code: m[1] ?? "", arg: m[2] ?? "", raw };
}

// ---- Aller à la vue Skills depuis une autre vue (type de projet)

let skillsNav: (() => void) | null = null;
let pendingQuery: string | null = null;

export function registerSkillsNav(fn: () => void): void {
  skillsNav = fn;
}

type ProjectNavFn = (id: number, where?: { tab: "settings"; section: "skills" }) => void;
let projectNav: ProjectNavFn | null = null;

export function registerProjectNav(fn: ProjectNavFn): void {
  projectNav = fn;
}

/** « Activer dans un projet » : ouvre Réglages > Skills du projet. */
export function openProjectSkills(projectId: number): void {
  projectNav?.(projectId, { tab: "settings", section: "skills" });
}

/** « Essayer » : ouvre le formulaire d'agent du projet, skill pré-cochée pour cet agent. */
export function trySkillIn(projectId: number, skill: TrySkill): void {
  projectNav?.(projectId);
  emitIntent({ kind: "newAgent", projectId, trySkill: skill });
}

export const skillsLibTry = (args: {
  projectId: number;
  name: string;
  cliId: string | null;
  profileId: number | null;
  owner: string;
  repo: string;
  skill: string;
  compare: boolean;
}): Promise<Agent[]> => invoke<Agent[]>("skills_lib_try", { ...args });

/** Ouvre la vue Skills ; `query` remplit la recherche. */
export function openSkillsView(query: string | null): void {
  pendingQuery = query;
  skillsNav?.();
}

/** Recherche demandée par une autre vue (consommée une seule fois). */
export function takePendingQuery(): string | null {
  const q = pendingQuery;
  pendingQuery = null;
  return q;
}

// ---- Type de projet

export interface ProjectTypeInfo {
  id: string;
  name: string;
  description: string;
  skills: { query: string; label: string }[];
  profiles: { role: string; tier: string }[];
  instructions: string;
  /** Combo de skills recommandé (identifiant du catalogue de packs). */
  combo: string;
}

export interface AppliedType {
  typeId: string;
  appliedAt: number;
  files: string[];
}

export const projectTypesRes = createResource<string, ProjectTypeInfo[]>((lang) =>
  invoke<ProjectTypeInfo[]>("project_types_list", { lang }),
);

export const appliedTypeRes = createResource<number, AppliedType | null>((projectId) =>
  invoke<AppliedType | null>("project_type_get", { projectId }),
);

export const previewType = (
  projectId: number,
  typeId: string,
  instructions: string,
  files: string[],
): Promise<FileDiff[]> => invoke<FileDiff[]>("project_type_preview", { projectId, typeId, instructions, files });

export const applyType = async (
  projectId: number,
  typeId: string,
  instructions: string,
  files: string[],
): Promise<string[]> => {
  const r = await invoke<string[]>("project_type_apply", { projectId, typeId, instructions, files });
  await appliedTypeRes.reload(projectId);
  return r;
};

export const clearType = async (projectId: number): Promise<string[]> => {
  const r = await invoke<string[]>("project_type_clear", { projectId });
  await appliedTypeRes.reload(projectId);
  return r;
};

// ---- Packs et combos de skills

export interface PackSource {
  label: string;
  url: string;
}

export interface PackInfo {
  id: string;
  repo: string;
  name: string;
  category: string;
  summary: string;
  skills: string[];
  clis: string[];
  license: string | null;
  stars: number;
  source: PackSource;
  note: string | null;
  installedCount: number;
  activeGlobal: boolean;
  activeProjects: number[];
}

export interface ComboStep {
  pack: string;
  alternatives: string[];
  optional: boolean;
  role: string;
}

export interface ComboInfo {
  id: string;
  kind: "combo" | "addon";
  name: string;
  when: string;
  steps: ComboStep[];
  singleEngine: boolean;
}

export interface PackRule {
  id: string;
  block: boolean;
  name: string;
  packs: string[];
  message: string;
}

export interface PackCaution {
  id: string;
  repo: string;
  pack: string | null;
  text: string;
}

export interface PackCatalog {
  curatedAt: string;
  categories: string[];
  packs: PackInfo[];
  combos: ComboInfo[];
  rules: PackRule[];
  cautions: PackCaution[];
  onlineEnabled: boolean;
  starsRefreshed: boolean;
}

export type PackSkillStatus = "activated" | "highRisk" | "missing" | "error";

export interface PackSkillOutcome {
  dir: string;
  name: string;
  status: PackSkillStatus;
  risk: "low" | "medium" | "high" | null;
  error: string | null;
}

export interface PackOutcome {
  pack: string;
  skills: PackSkillOutcome[];
  error: string | null;
}

export interface PackInstallReport {
  packs: PackOutcome[];
  warnings: string[];
  replaced: string[];
}

export const packsRes = createResource<string, PackCatalog>((lang) =>
  invoke<PackCatalog>("skill_packs_list", { lang }),
);

export const installPack = async (args: {
  packOrCombo: string;
  scope: Scope;
  projectId: number | null;
  replace: boolean;
  confirmHigh: boolean;
  agentsPointer: boolean;
}): Promise<PackInstallReport> => {
  try {
    return await invoke<PackInstallReport>("skill_pack_install", args);
  } finally {
    await installedRes.reload("all");
    await Promise.all([packsRes.reload("fr"), packsRes.reload("en")]);
  }
};

/** Erreur d'exclusion `EXCLUSION:<règle>:<packs actifs>:<pack voulu>`. */
export function exclusionError(e: unknown): { rule: string; active: string[]; wanted: string } | null {
  const { code, arg } = libError(e);
  if (code !== "EXCLUSION") return null;
  const [rule = "", active = "", wanted = ""] = arg.split(":");
  return { rule, active: active.split(",").filter((x) => x !== ""), wanted };
}

export interface RecommendedProof {
  suite: "shop" | "ponytail" | "swebench";
  tasks: number;
  costVsBaselinePct: number;
  successOk: number;
  successTotal: number;
  measuredOn: string;
}

export interface RecommendedEvaluated {
  name: "ponytail" | "compactor";
  verdict: "rejected";
  reason: "ponytail" | "compactor";
  measuredOn: string | null;
}

export interface RecommendedPack {
  id: string;
  levers: ("lean" | "effort" | "routing")[];
  proofs: RecommendedProof[];
  evaluated: RecommendedEvaluated[];
  extraSkills: { repo: string; skill: string }[];
  needsDownloadConfirm: boolean;
}

export interface RecommendedState {
  pack: RecommendedPack;
  enabled: boolean;
}

export const recommendedRes = createResource<"all", RecommendedState>(() =>
  invoke<RecommendedState>("recommended_pack"),
);

export const setRecommended = async (enabled: boolean): Promise<RecommendedState> => {
  const st = await invoke<RecommendedState>("recommended_pack_set", { enabled });
  await recommendedRes.reload("all");
  return st;
};
