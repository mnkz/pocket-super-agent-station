import { invoke } from "@tauri-apps/api/core";
import { createResource } from "./resource";

export type Role = "orchestrator" | "dev" | "reviewer" | "tester" | "researcher" | "designer" | "custom";
export type PermissionMode = "ask" | "auto-edit" | "full-auto";

export const ROLES: readonly Role[] = ["orchestrator", "dev", "reviewer", "tester", "researcher", "designer", "custom"];
export const PERMISSION_MODES: readonly PermissionMode[] = ["ask", "auto-edit", "full-auto"];

export interface Profile {
  id: number;
  name: string;
  role: Role;
  cliId: string;
  model: string | null;
  permissionMode: PermissionMode;
  extraArgs: string[];
  instructions: string;
  skills: string[];
  builtin: boolean;
}

/** Profil à enregistrer ; sans `id`, c'est une création. */
export type ProfileInput = Omit<Profile, "id" | "builtin"> & { id?: number };

export interface Skill {
  name: string;
  description: string;
  source: "global" | "project";
}

export const profilesRes = createResource<"all", Profile[]>(() => invoke<Profile[]>("list_profiles"));

/** Skills lisibles ; la clé 0 désigne « sans projet ». */
export const skillsRes = createResource<number, Skill[]>((projectId) =>
  invoke<Skill[]>("list_skills", { projectId: projectId === 0 ? null : projectId }),
);

/** Contexte minimal d'un agent réel (désactivé par défaut) : `lean` ne garde que le MCP de la station et les outils de code (skills gardées), `minimal` coupe aussi les skills, `bare` saute en plus hooks et plugins. */
export type ContextMode = "off" | "lean" | "minimal" | "bare";
export const CONTEXT_MODES: readonly ContextMode[] = ["off", "lean", "minimal", "bare"];

export interface ProfileContext {
  profileId: number;
  context: ContextMode;
  effortByTier: boolean;
}

export const profileContextRes = createResource<"all", ProfileContext[]>(() =>
  invoke<ProfileContext[]>("profile_context_list"),
);

export async function saveProfileContext(profileId: number, context: ContextMode, effortByTier: boolean): Promise<void> {
  await invoke<void>("profile_context_set", { profileId, context, effortByTier });
  await profileContextRes.reload("all");
}

export interface ModelOption {
  id: string;
  label: string;
  recommended: boolean;
}

/** Catalogue de modèles par CLI (menus déroulants), statique côté Rust. */
export const modelCatalogRes = createResource<"all", Record<string, ModelOption[]>>(() =>
  invoke<Record<string, ModelOption[]>>("model_catalog"),
);

export type PresetUnavailable = "missing" | "disabled" | "disconnected";

export interface PresetInfo {
  id: string;
  name: string;
  description: string;
  role: Role;
  cliId: string;
  cliName: string;
  model: string | null;
  unavailable: PresetUnavailable | null;
}

export const presetsRes = createResource<"all", PresetInfo[]>(() => invoke<PresetInfo[]>("list_presets"));

/** Crée un profil normal depuis un preset. */
export async function addProfileFromPreset(id: string): Promise<Profile> {
  const saved = await invoke<Profile>("add_profile_from_preset", { id });
  await profilesRes.reload("all");
  return saved;
}

export async function saveProfile(input: ProfileInput): Promise<Profile> {
  const saved = await invoke<Profile>("save_profile", { profile: input });
  await profilesRes.reload("all");
  return saved;
}

export async function deleteProfile(id: number): Promise<void> {
  await invoke<void>("delete_profile", { id });
  await profilesRes.reload("all");
}

export async function resetBuiltinProfiles(): Promise<void> {
  const list = await invoke<Profile[]>("reset_builtin_profiles");
  profilesRes.set("all", list);
}
