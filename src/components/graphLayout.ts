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
  /** Tracé orthogonal par un tronc commun, quand l'orchestrateur a plusieurs enfants. */
  path?: string;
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
  /** Rangées réparties en colonnes (calculé après tri). */
  cols: Row[][];
  /** Plusieurs colonnes : les relecteurs sont posés sous leur auteur, dans la même colonne. */
  inline: boolean;
  /** Relecteurs de l'orchestrateur : sous les enfants. */
  headReviewers: Agent[];
}

const stack = (hs: number[]): number => hs.reduce((a, b) => a + b, 0) + ITEM_GAP * Math.max(0, hs.length - 1);

/** Hauteur maximale d'une colonne d'enfants : quatre cartes complètes. */
const COL_CAP = 4 * EST_H + 3 * ITEM_GAP;

/** Répartit des hauteurs en colonnes consécutives sans dépasser `COL_CAP` ; renvoie les indices par colonne. */
function pack(hs: number[]): number[][] {
  const out: number[][] = [];
  let cur: number[] = [];
  let curH = 0;
  hs.forEach((h, i) => {
    if (cur.length > 0 && curH + ITEM_GAP + h > COL_CAP) {
      out.push(cur);
      cur = [];
      curH = 0;
    }
    curH += (cur.length > 0 ? ITEM_GAP : 0) + h;
    cur.push(i);
  });
  if (cur.length > 0) out.push(cur);
  return out;
}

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
  finished: ReadonlySet<number> = new Set<number>(),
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
      const b: Block = { head: a, rows: [], headReviewers: reviewersOf.get(a.id) ?? [], cols: [], inline: false };
      blocks.push(b);
      blockOf.set(a.id, b);
    } else if (parentOrch(a) === null) {
      blocks.push({ head: null, rows: [rowOf(a)], headReviewers: [], cols: [], inline: false });
    }
  }
  for (const a of agents) {
    const p = level(a) === "agent" ? parentOrch(a) : null;
    if (p !== null) blockOf.get(p.id)?.rows.push(rowOf(a));
  }
  // Enfants d'un orchestrateur : en cours d'abord, puis terminés (les plus récents en premier).
  const rowH = (r: Row, inline: boolean): number =>
    inline
      ? hOf(r.author.id) + (r.reviewers.length > 0 ? ITEM_GAP + stack(r.reviewers.map((v) => hOf(v.id))) : 0)
      : Math.max(hOf(r.author.id), stack(r.reviewers.map((v) => hOf(v.id))));
  for (const b of blocks) {
    if (b.head !== null) {
      b.rows.sort((p, q) => {
        const fp = finished.has(p.author.id);
        const fq = finished.has(q.author.id);
        if (fp !== fq) return fp ? 1 : -1;
        return fp ? q.author.id - p.author.id : p.author.id - q.author.id;
      });
    }
    let groups = pack(b.rows.map((r) => rowH(r, false)));
    if (groups.length > 1) {
      b.inline = true;
      groups = pack(b.rows.map((r) => rowH(r, true)));
    }
    b.cols = groups.map((g) => g.flatMap((i) => (b.rows[i] === undefined ? [] : [b.rows[i] as Row])));
  }
  const nAgentCols = Math.max(1, ...blocks.map((b) => b.cols.length));
  const revInColumn = (b: Block): boolean => !b.inline;
  const hasRevCol = blocks.some((b) => b.headReviewers.length > 0 || (revInColumn(b) && b.rows.some((r) => r.reviewers.length > 0)));

  const hasOrch = blocks.some((b) => b.head !== null);
  const hasAgent = agents.some((a) => level(a) === "agent");
  const hasRev = hasRevCol;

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
    const n = key === "agent" ? nAgentCols : 1;
    const span = n * WIDTH[key] + (n - 1) * COL_GAP;
    cols.push({ key, x, w: span });
    colX.set(key, x);
    x += span + COL_GAP;
  }
  const agentX = (k: number): number => (colX.get("agent") ?? PAD) + k * (WIDTH.agent + COL_GAP);
  const width = x - COL_GAP + PAD;

  const boxes = new Map<number, LBox>();
  const place = (id: number, level: Level, cy: number, px?: number): void => {
    const h = hOf(id);
    boxes.set(id, { x: px ?? colX.get(level) ?? PAD, y: cy - h / 2, w: WIDTH[level], h, cy });
  };
  /** Tronc commun (bas des colonnes d'enfants) par orchestrateur. */
  const rails = new Map<number, number>();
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
    const colRowHs = b.cols.map((c) => c.map((r) => rowH(r, b.inline)));
    const kidsH = Math.max(0, ...colRowHs.map(stack));
    const extraH = stack(b.headReviewers.map((v) => hOf(v.id)));
    const colH = kidsH + (extraH > 0 ? (kidsH > 0 ? ITEM_GAP : 0) + extraH : 0);
    const headCy = b.rows.length > 0 ? kidsH / 2 : colH / 2;
    const headH = b.head === null ? 0 : hOf(b.head.id);
    const top = Math.min(0, b.head === null ? 0 : headCy - headH / 2);
    const bottom = Math.max(colH, b.head === null ? 0 : headCy + headH / 2);
    const origin = cursor - top;
    b.cols.forEach((col, k) => {
      let y = 0;
      col.forEach((r, i) => {
        const rh = colRowHs[k]?.[i] ?? 0;
        if (b.inline) {
          // Auteur en haut de la rangée, relecteurs juste dessous : le lien de relecture reste court.
          const ah = hOf(r.author.id);
          place(r.author.id, "agent", origin + y + ah / 2, agentX(k));
          let ry = origin + y + ah + ITEM_GAP;
          for (const v of r.reviewers) {
            place(v.id, "reviewer", ry + hOf(v.id) / 2, agentX(k));
            ry += hOf(v.id) + ITEM_GAP;
          }
        } else {
          place(r.author.id, "agent", origin + y + rh / 2);
          placeReviewers(r.reviewers, origin + y + rh / 2);
        }
        y += rh + ITEM_GAP;
      });
    });
    if (b.head !== null) {
      rails.set(b.head.id, origin + kidsH + 10);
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
    const edge: LEdge = { from: p === null ? null : p.id, to: a.id };
    const pb = p === null ? undefined : boxes.get(p.id);
    const cb = boxes.get(a.id);
    const blk = p === null ? undefined : blockOf.get(p.id);
    if (p !== null && pb !== undefined && cb !== undefined && blk !== undefined && blk.rows.length > 1) {
      // Tronc commun dans la gouttière avant chaque colonne ; les colonnes suivantes passent sous les cartes.
      const k = blk.cols.findIndex((c) => c.some((r) => r.author.id === a.id));
      const x1 = pb.x + pb.w;
      const g0 = x1 + COL_GAP / 2;
      const gk = agentX(k) - COL_GAP / 2;
      const rail = rails.get(p.id) ?? cb.cy;
      edge.path =
        k <= 0
          ? `M${x1} ${pb.cy} H ${g0} V ${cb.cy} H ${cb.x}`
          : `M${x1} ${pb.cy} H ${g0} V ${rail} H ${gk} V ${cb.cy} H ${cb.x}`;
    }
    tree.push(edge);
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
