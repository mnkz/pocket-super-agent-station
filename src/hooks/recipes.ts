import { useEffect } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { createResource } from "./resource";

export type RecipeStatus = "proposed" | "running" | "paused" | "done" | "failed" | "cancelled";
export type StepKind = "agent" | "check" | "review" | "test" | "merge";
export type StepStatus = "todo" | "running" | "done" | "failed" | "blocked";

export interface RecipeRun {
  id: number;
  projectId: number;
  name: string;
  status: RecipeStatus;
  budgetUsd: number | null;
  spentUsd: number;
  createdAt: number;
  endedAt: number | null;
  ownerAgentId: number | null;
}

export interface RecipeStep {
  id: number;
  extId: string;
  kind: StepKind;
  title: string;
  status: StepStatus;
  phase: number;
  deps: string[];
  of: string[];
  check: string | null;
  retries: number;
  attempts: number;
  agentId: number | null;
  profile: string | null;
  tier: string | null;
  costUsd: number;
  lastOutput: string;
}

export interface RecipeRunView {
  run: RecipeRun;
  steps: RecipeStep[];
}

export interface SavedRecipe {
  id: number;
  name: string;
  createdAt: number;
  steps: { id: string; kind: StepKind; title: string }[];
  recipe: unknown;
}

export const recipeRunRes = createResource<number, RecipeRunView | null>((projectId) =>
  invoke<RecipeRunView | null>("recipe_run_get", { projectId }),
);

export const recipesRes = createResource<"all", SavedRecipe[]>(() => invoke<SavedRecipe[]>("recipes_list"));

/** Run de recette du projet, rechargé à chaque événement `recipe-changed`. */
export function useRecipeRun(projectId: number): RecipeRunView | null {
  const res = recipeRunRes.use(projectId);
  useEffect(() => {
    const un = listen<number>("recipe-changed", (e) => {
      if (e.payload === projectId) void recipeRunRes.reload(projectId);
    });
    return () => {
      void un.then((f) => f());
    };
  }, [projectId]);
  return res.data ?? null;
}

/** Recettes enregistrées. */
export function useRecipes(): SavedRecipe[] {
  const res = recipesRes.use("all");
  useEffect(() => {
    const un = listen("recipe-changed", () => void recipesRes.reload("all"));
    return () => {
      void un.then((f) => f());
    };
  }, []);
  return res.data ?? [];
}
