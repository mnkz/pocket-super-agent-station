import { invoke } from "@tauri-apps/api/core";
import { createResource } from "./resource";

export type Tier = "light" | "standard" | "heavy";

export const TIERS: readonly Tier[] = ["light", "standard", "heavy"];

export interface RoutingInfo {
  /** Mots-clés (FR et EN) d'une tâche mécanique ; `*` marque un radical. */
  light: string[];
  /** Mots-clés d'une tâche de fond : ils l'emportent sur les mécaniques. */
  heavy: string[];
  /** Modèles proposés par CLI (jamais appliqués d'office). */
  suggestions: Record<string, string[]>;
}

export const routingInfoRes = createResource<"all", RoutingInfo>(() => invoke<RoutingInfo>("routing_info"));
