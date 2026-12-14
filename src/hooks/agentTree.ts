/** Arbre orchestrateur → agents lancés → relecteurs, à plat avec la profondeur. */
export interface TreeNode<T> {
  item: T;
  depth: number;
  /** Nombre de descendants directs. */
  children: number;
  /** Dernier enfant de son parent (trait de guide arrondi). */
  last: boolean;
}

interface Linked {
  id: number;
  parentAgentId: number | null;
  reviewOf: number | null;
}

/**
 * Aplatit les agents en arbre. Les orphelins (parent absent de la liste) sont des racines.
 * Les descendants des ids de `collapsed` sont omis.
 */
export function buildAgentTree<T extends Linked>(items: T[], collapsed: ReadonlySet<number>): TreeNode<T>[] {
  const ids = new Set(items.map((i) => i.id));
  const kids = new Map<number, T[]>();
  const roots: T[] = [];
  for (const i of items) {
    const p = i.parentAgentId ?? i.reviewOf;
    if (p !== null && p !== i.id && ids.has(p)) kids.set(p, [...(kids.get(p) ?? []), i]);
    else roots.push(i);
  }
  const out: TreeNode<T>[] = [];
  const seen = new Set<number>();
  const walk = (i: T, depth: number, last: boolean) => {
    if (seen.has(i.id)) return;
    seen.add(i.id);
    const c = kids.get(i.id) ?? [];
    out.push({ item: i, depth, children: c.length, last });
    if (collapsed.has(i.id)) return;
    c.forEach((k, idx) => walk(k, depth + 1, idx === c.length - 1));
  };
  roots.forEach((r, idx) => walk(r, 0, idx === roots.length - 1));
  return out;
}
