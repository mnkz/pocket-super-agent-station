import type { TaskItem } from "../hooks/taskgraph";
import { edgePath } from "./graphLayout";

export const PLAN_W = 240;
export const PLAN_H = 104;
export const PLAN_COL_GAP = 72;
const ROW_GAP = 14;

export interface PlanBox {
  task: TaskItem;
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface PlanEdge {
  key: string;
  /** Tâche dont dépend la cible. */
  from: number;
  to: number;
  d: string;
}

export interface PlanLayout {
  boxes: PlanBox[];
  edges: PlanEdge[];
  width: number;
  height: number;
}

/** Niveau topologique : 0 sans dépendance, sinon 1 + le plus haut niveau des dépendances (cycles ignorés). */
function levels(tasks: TaskItem[]): Map<string, number> {
  const byExt = new Map(tasks.map((t) => [t.extId, t]));
  const memo = new Map<string, number>();
  const visit = (id: string, trail: Set<string>): number => {
    const known = memo.get(id);
    if (known !== undefined) return known;
    const task = byExt.get(id);
    if (task === undefined || trail.has(id)) return -1;
    trail.add(id);
    const lv = 1 + Math.max(-1, ...task.deps.map((d) => visit(d, trail)));
    trail.delete(id);
    memo.set(id, lv);
    return lv;
  };
  for (const t of tasks) visit(t.extId, new Set());
  return memo;
}

/**
 * Plan en colonnes par niveau, cartes de taille fixe (aucun chevauchement possible),
 * posé à partir de `(x0, y0)`. Dans une colonne, l'ordre suit la hauteur moyenne des
 * dépendances pour limiter les croisements.
 */
export function layoutPlan(tasks: TaskItem[], x0: number, y0: number): PlanLayout {
  const lv = levels(tasks);
  const cols: TaskItem[][] = [];
  for (const t of tasks) {
    const l = lv.get(t.extId) ?? 0;
    (cols[l] ??= []).push(t);
  }
  const rank = new Map<string, number>();
  const boxes: PlanBox[] = [];
  let height = 0;
  cols.forEach((col, ci) => {
    if (col === undefined) return;
    const key = (t: TaskItem): number => {
      const r = t.deps.flatMap((d) => (rank.has(d) ? [rank.get(d) as number] : []));
      return r.length === 0 ? Number.MAX_SAFE_INTEGER : r.reduce((a, b) => a + b, 0) / r.length;
    };
    const sorted = ci === 0 ? col : [...col].sort((a, b) => key(a) - key(b));
    sorted.forEach((task, ri) => {
      rank.set(task.extId, ri);
      boxes.push({ task, x: x0 + ci * (PLAN_W + PLAN_COL_GAP), y: y0 + ri * (PLAN_H + ROW_GAP), w: PLAN_W, h: PLAN_H });
    });
    height = Math.max(height, sorted.length * (PLAN_H + ROW_GAP) - ROW_GAP);
  });
  const at = new Map(boxes.map((b) => [b.task.extId, b]));
  const edges: PlanEdge[] = [];
  for (const b of boxes) {
    for (const d of b.task.deps) {
      const a = at.get(d);
      if (a === undefined || a === b) continue;
      edges.push({ key: `${a.task.id}-${b.task.id}`, from: a.task.id, to: b.task.id, d: edgePath(a.x + a.w, a.y + a.h / 2, b.x - 3, b.y + b.h / 2) });
    }
  }
  const width = cols.length === 0 ? 0 : cols.length * PLAN_W + (cols.length - 1) * PLAN_COL_GAP;
  return { boxes, edges, width, height };
}
