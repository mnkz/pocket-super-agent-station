import type { Agent } from "../hooks/data";

/** Niveau (colonne) d'un nœud, de gauche à droite après la colonne du projet. */
export type Level = "orchestrator" | "agent" | "reviewer";

export const ROOT_W = 200;
export const COL_GAP = 96;
/** Bandeau des titres de colonnes. */
export const LABEL_H = 30;
export const PAD = 24;
/** Écart vertical entre deux cartes d'un même groupe, et entre deux groupes. */
export const ITEM_GAP = 14;
export const GROUP_GAP = 30;
/** Hauteur supposée d'une carte tant qu'elle n'est pas mesurée. */
export const EST_H = 132;

export const TERM_W = 200;

const WIDTH: Record<Level, number> = { orchestrator: 288, agent: 264, reviewer: 264 };

/** Hauteurs mesurées des cartes, par id d'agent ; `"root"` pour le nœud projet ; `-id` pour le terminal de session `id`. */
export type Heights = ReadonlyMap<number | "root", number>;

export interface LBox {
  x: number;
  /** Bord haut. */
  y: number;
  w: number;
  h: number;
  /** Centre vertical (point d'ancrage des arêtes). */
  cy: number;
}

export interface LNode extends LBox {
  agent: Agent;
  level: Level;
}

export interface LCol {
  key: "terminal" | "project" | Level;
  x: number;
  w: number;
}

export interface LTerm extends LBox {
  /** Identifiant de session du terminal. */
  id: number;
}

export interface LEdge {
  /** `null` : le projet. */
  from: number | null;
  to: number;
}

export interface Layout {
  nodes: LNode[];
  root: LBox;
  /** Terminaux hors agents, à gauche du projet. */
  terms: LTerm[];
  cols: LCol[];
  /** Arêtes hiérarchiques (projet vers orchestrateur ou agent manuel, orchestrateur vers enfant). */
  tree: LEdge[];
  /** Auteur vers relecteur. */
  reviews: LEdge[];
  width: number;
  height: number;
}

/** Une ligne : un agent et ses relecteurs empilés à sa droite. */
interface Row {
  author: Agent;
  reviewers: Agent[];
}

/** Un groupe vertical contigu : un orchestrateur avec ses enfants, ou un agent seul. */
interface Block {
  head: Agent | null;
  rows: Row[];
  /** Relecteurs de l'orchestrateur : sous les enfants. */
  headReviewers: Agent[];
}

const stack = (hs: number[]): number => hs.reduce((a, b) => a + b, 0) + ITEM_GAP * Math.max(0, hs.length - 1);

/**
 * Disposition hiérarchique de gauche à droite : projet, orchestrateurs, agents
 * (enfants d'orchestrateur ou créés à la main, rattachés au projet), relecteurs.
 *
 * Placement vertical à partir des hauteurs réelles des cartes :
 * - un groupe (orchestrateur + enfants, ou agent seul) est un bloc contigu ;
 *   l'orchestrateur est centré sur ses enfants ;
 * - les groupes se suivent dans l'ordre de création, sans se chevaucher : aucune
 *   arête ne croise un autre groupe, et la colonne des orchestrateurs est vide
 *   en face d'un agent direct (l'arête du projet y passe librement) ;
 * - le projet est centré sur l'ensemble des groupes de premier niveau ;
 * - un relecteur est à droite de l'agent qu'il relit.
 * La taille du canevas suit le contenu ; rien ne sort au-dessus de `LABEL_H`.
 */
export function layoutGraph(
  agents: Agent[],
  isOrchestrator: (a: Agent) => boolean,
  heights: Heights,
  termIds: number[] = [],
): Layout {
  const hOf = (id: number | "root"): number => heights.get(id) ?? EST_H;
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
  const rowOf = (a: Agent): Row => ({ author: a, reviewers: reviewersOf.get(a.id) ?? [] });

  const blocks: Block[] = [];
  const blockOf = new Map<number, Block>();
  for (const a of agents) {
    const l = level(a);
    if (l === "reviewer") continue;
    if (l === "orchestrator") {
      const b: Block = { head: a, rows: [], headReviewers: reviewersOf.get(a.id) ?? [] };
      blocks.push(b);
      blockOf.set(a.id, b);
    } else if (parentOrch(a) === null) {
      blocks.push({ head: null, rows: [rowOf(a)], headReviewers: [] });
    }
  }
  for (const a of agents) {
    const p = level(a) === "agent" ? parentOrch(a) : null;
    if (p !== null) blockOf.get(p.id)?.rows.push(rowOf(a));
  }

  const hasOrch = blocks.some((b) => b.head !== null);
  const hasAgent = agents.some((a) => level(a) === "agent");
  const hasRev = agents.some(isReviewer);

  // Colonnes utilisées uniquement : pas de colonne vide.
  const cols: LCol[] = [];
  let x0 = PAD;
  if (termIds.length > 0) {
    cols.push({ key: "terminal", x: PAD, w: TERM_W });
    x0 = PAD + TERM_W + COL_GAP;
  }
  cols.push({ key: "project", x: x0, w: ROOT_W });
  const colX = new Map<Level, number>();
  let x = x0 + ROOT_W + COL_GAP;
  for (const key of ["orchestrator", "agent", "reviewer"] as const) {
    const used = key === "orchestrator" ? hasOrch : key === "agent" ? hasAgent : hasRev;
    if (!used) continue;
    cols.push({ key, x, w: WIDTH[key] });
    colX.set(key, x);
    x += WIDTH[key] + COL_GAP;
  }
  const width = x - COL_GAP + PAD;

  const boxes = new Map<number, LBox>();
  const place = (id: number, level: Level, cy: number): void => {
    const h = hOf(id);
    boxes.set(id, { x: colX.get(level) ?? PAD, y: cy - h / 2, w: WIDTH[level], h, cy });
  };
  /** Empile des relecteurs centrés sur `cy`. */
  const placeReviewers = (rs: Agent[], cy: number): void => {
    let top = cy - stack(rs.map((r) => hOf(r.id))) / 2;
    for (const r of rs) {
      place(r.id, "reviewer", top + hOf(r.id) / 2);
      top += hOf(r.id) + ITEM_GAP;
    }
  };

  let cursor = LABEL_H;
  const topCenters: number[] = [];
  for (const b of blocks) {
    // Coordonnées relatives au haut du bloc ; décalées ensuite pour que rien ne passe sous 0.
    const rowHs = b.rows.map((r) => Math.max(hOf(r.author.id), stack(r.reviewers.map((v) => hOf(v.id)))));
    const kidsH = stack(rowHs);
    const extraH = stack(b.headReviewers.map((v) => hOf(v.id)));
    const colH = kidsH + (extraH > 0 ? (kidsH > 0 ? ITEM_GAP : 0) + extraH : 0);
    const headCy = b.rows.length > 0 ? kidsH / 2 : colH / 2;
    const headH = b.head === null ? 0 : hOf(b.head.id);
    const top = Math.min(0, b.head === null ? 0 : headCy - headH / 2);
    const bottom = Math.max(colH, b.head === null ? 0 : headCy + headH / 2);
    const origin = cursor - top;
    let y = 0;
    b.rows.forEach((r, i) => {
      const rh = rowHs[i] ?? 0;
      place(r.author.id, "agent", origin + y + rh / 2);
      placeReviewers(r.reviewers, origin + y + rh / 2);
      y += rh + ITEM_GAP;
    });
    if (b.head !== null) {
      place(b.head.id, "orchestrator", origin + headCy);
      if (extraH > 0) {
        const start = origin + kidsH + (kidsH > 0 ? ITEM_GAP : 0);
        placeReviewers(b.headReviewers, start + extraH / 2);
      }
      topCenters.push(origin + headCy);
    } else {
      for (const r of b.rows) topCenters.push(boxes.get(r.author.id)?.cy ?? origin);
    }
    cursor = origin + bottom + GROUP_GAP;
  }

  // Le projet est centré sur ses enfants directs, sans sortir du canevas.
  const rootH = hOf("root");
  const contentBottom = blocks.length === 0 ? LABEL_H : cursor - GROUP_GAP;
  const mid = topCenters.length === 0 ? LABEL_H + rootH / 2 : ((topCenters[0] ?? 0) + (topCenters[topCenters.length - 1] ?? 0)) / 2;
  const rootCy = Math.max(LABEL_H + rootH / 2, mid);
  const root: LBox = { x: x0, y: rootCy - rootH / 2, w: ROOT_W, h: rootH, cy: rootCy };

  // Terminaux : empilés, centrés sur le projet sans passer sous le bandeau des titres.
  const termHs = termIds.map((id) => hOf(-id));
  let ty = Math.max(LABEL_H, rootCy - stack(termHs) / 2);
  const terms: LTerm[] = termIds.map((id, i) => {
    const h = termHs[i] ?? EST_H;
    const t: LTerm = { id, x: PAD, y: ty, w: TERM_W, h, cy: ty + h / 2 };
    ty += h + ITEM_GAP;
    return t;
  });
  const termsBottom = termIds.length > 0 ? ty - ITEM_GAP : 0;

  const nodes: LNode[] = [];
  for (const a of agents) {
    const box = boxes.get(a.id);
    if (box !== undefined) nodes.push({ ...box, agent: a, level: level(a) });
  }
  const tree: LEdge[] = [];
  for (const a of agents) {
    if (level(a) === "reviewer") continue;
    const p = level(a) === "agent" ? parentOrch(a) : null;
    tree.push({ from: p === null ? null : p.id, to: a.id });
  }
  const reviews: LEdge[] = agents.filter(isReviewer).map((r) => ({ from: r.reviewOf, to: r.id }));
  const height = Math.max(contentBottom, root.y + root.h, termsBottom) + PAD;
  return { nodes, root, terms, cols, tree, reviews, width, height };
}

/**
 * Arête du bord droit d'un parent au milieu du bord gauche d'un enfant : une
 * courbe en S dans la gouttière suivant le parent, puis un trait horizontal si
 * des colonnes intermédiaires sont traversées (elles sont vides à cette hauteur).
 */
export function edgePath(x1: number, y1: number, x2: number, y2: number): string {
  const gx = Math.min(x2, x1 + COL_GAP);
  const dx = Math.max(12, (gx - x1) / 2);
  const curve = `M${x1} ${y1} C ${x1 + dx} ${y1}, ${gx - dx} ${y2}, ${gx} ${y2}`;
  return gx < x2 ? `${curve} H ${x2}` : curve;
}
