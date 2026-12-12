import type { Agent } from "../hooks/data";

/** Niveau (colonne) d'un nœud, de gauche à droite après la colonne du projet. */
export type Level = "orchestrator" | "agent" | "reviewer";

/** Hauteur d'une ligne : une carte d'agent y tient avec de l'air autour. */
export const ROW = 184;
export const ROOT_W = 200;
export const COL_GAP = 88;
/** Bandeau des titres de colonnes. */
export const LABEL_H = 30;
export const PAD = 24;

const WIDTH: Record<Level, number> = { orchestrator: 288, agent: 264, reviewer: 264 };

export interface LNode {
  agent: Agent;
  level: Level;
  /** Bord gauche, centre vertical. */
  x: number;
  y: number;
  w: number;
}

export interface LCol {
  key: "project" | Level;
  x: number;
  w: number;
}

export interface LEdge {
  /** `null` : le projet. */
  from: number | null;
  to: number;
}

export interface Layout {
  nodes: LNode[];
  root: { x: number; y: number; w: number };
  cols: LCol[];
  /** Arêtes hiérarchiques (projet vers orchestrateur ou agent manuel, orchestrateur vers enfant). */
  tree: LEdge[];
  /** Auteur vers relecteur. */
  reviews: LEdge[];
  width: number;
  height: number;
}

interface Block {
  head: Agent | null;
  kids: Agent[];
}

/**
 * Disposition hiérarchique de gauche à droite : projet, orchestrateurs, agents
 * (enfants d'orchestrateur ou créés à la main, rattachés au projet), relecteurs.
 * Un relecteur est toujours dans la colonne la plus à droite, sur la ligne de
 * l'agent qu'il relit ; les lignes ne se chevauchent jamais.
 */
export function layoutGraph(agents: Agent[], isOrchestrator: (a: Agent) => boolean): Layout {
  const byId = new Map(agents.map((a) => [a.id, a]));
  const isReviewer = (a: Agent): boolean => a.reviewOf !== null && byId.has(a.reviewOf);
  const reviewersOf = new Map<number, Agent[]>();
  for (const a of agents) {
    if (!isReviewer(a) || a.reviewOf === null) continue;
    const list = reviewersOf.get(a.reviewOf) ?? [];
    list.push(a);
    reviewersOf.set(a.reviewOf, list);
  }
  const level = (a: Agent): Level => (isReviewer(a) ? "reviewer" : isOrchestrator(a) ? "orchestrator" : "agent");
  const parentOrch = (a: Agent): Agent | null => {
    const p = a.parentAgentId === null ? undefined : byId.get(a.parentAgentId);
    return p !== undefined && level(p) === "orchestrator" ? p : null;
  };

  // Blocs verticaux, dans l'ordre de création : un orchestrateur avec ses enfants, ou un agent seul.
  const blocks: Block[] = [];
  const blockOf = new Map<number, Block>();
  for (const a of agents) {
    const l = level(a);
    if (l === "reviewer") continue;
    if (l === "orchestrator") {
      const b: Block = { head: a, kids: [] };
      blocks.push(b);
      blockOf.set(a.id, b);
    } else if (parentOrch(a) === null) {
      blocks.push({ head: null, kids: [a] });
    }
  }
  for (const a of agents) {
    const p = level(a) === "agent" ? parentOrch(a) : null;
    if (p !== null) blockOf.get(p.id)?.kids.push(a);
  }

  const centers = new Map<number, number>();
  const nodes: LNode[] = [];
  const reviewerPlaced: { reviewer: Agent; y: number }[] = [];
  let slot = 0;
  const slotY = (s: number): number => LABEL_H + s * ROW + ROW / 2;
  const topLevel: number[] = [];

  for (const b of blocks) {
    const start = slot;
    const kidYs: number[] = [];
    for (const k of b.kids) {
      const rs = reviewersOf.get(k.id) ?? [];
      const y = slotY(slot);
      centers.set(k.id, y);
      kidYs.push(y);
      rs.forEach((r, i) => reviewerPlaced.push({ reviewer: r, y: slotY(slot + i) }));
      slot += Math.max(1, rs.length);
    }
    if (b.head !== null) {
      const extra = reviewersOf.get(b.head.id) ?? [];
      if (kidYs.length === 0 && extra.length === 0) slot += 1;
      // Relecteurs d'un orchestrateur : sous ses enfants, sans chevauchement.
      extra.forEach((r) => {
        reviewerPlaced.push({ reviewer: r, y: slotY(slot) });
        slot += 1;
      });
      const mid =
        kidYs.length > 0
          ? ((kidYs[0] ?? 0) + (kidYs[kidYs.length - 1] ?? 0)) / 2
          : slotY(start);
      centers.set(b.head.id, mid);
      topLevel.push(b.head.id);
    } else {
      for (const k of b.kids) topLevel.push(k.id);
    }
  }
  // Les relecteurs d'un agent sans relation d'ordre : alignés sur leur auteur.
  const hasOrch = blocks.some((b) => b.head !== null);
  const hasAgent = agents.some((a) => level(a) === "agent");
  const hasRev = reviewerPlaced.length > 0;

  // Colonnes utilisées.
  const cols: LCol[] = [{ key: "project", x: PAD, w: ROOT_W }];
  const colX = new Map<Level, number>();
  let x = PAD + ROOT_W + COL_GAP;
  for (const key of ["orchestrator", "agent", "reviewer"] as const) {
    const used = key === "orchestrator" ? hasOrch : key === "agent" ? hasAgent : hasRev;
    if (!used) continue;
    cols.push({ key, x, w: WIDTH[key] });
    colX.set(key, x);
    x += WIDTH[key] + COL_GAP;
  }
  const width = x - COL_GAP + PAD;

  for (const a of agents) {
    const l = level(a);
    if (l === "reviewer") continue;
    nodes.push({ agent: a, level: l, x: colX.get(l) ?? PAD, y: centers.get(a.id) ?? slotY(0), w: WIDTH[l] });
  }
  for (const { reviewer, y } of reviewerPlaced) {
    nodes.push({ agent: reviewer, level: "reviewer", x: colX.get("reviewer") ?? PAD, y, w: WIDTH.reviewer });
  }

  const tops = topLevel.map((id) => centers.get(id) ?? 0);
  const rootY = tops.length === 0 ? slotY(0) : ((tops[0] ?? 0) + (tops[tops.length - 1] ?? 0)) / 2;
  const tree: LEdge[] = [];
  for (const a of agents) {
    const l = level(a);
    if (l === "reviewer") continue;
    const p = l === "agent" ? parentOrch(a) : null;
    tree.push({ from: p === null ? null : p.id, to: a.id });
  }
  const reviews: LEdge[] = reviewerPlaced.map(({ reviewer }) => ({ from: reviewer.reviewOf, to: reviewer.id }));
  const height = LABEL_H + Math.max(1, slot) * ROW + PAD / 2;
  return { nodes, root: { x: PAD, y: rootY, w: ROOT_W }, cols, tree, reviews, width, height };
}
