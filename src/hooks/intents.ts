import { useEffect, useRef, useSyncExternalStore } from "react";

/**
 * Intentions de l'interface (palette de commandes, mission control) : le composant qui possède
 * déjà la logique et le formulaire les exécute. Une intention reste en attente tant que son
 * composant n'est pas monté (changement de vue), puis elle est consommée une seule fois.
 */
/** Skill à essayer : le formulaire d'agent la copie dans CET agent uniquement. */
export interface TrySkill {
  owner: string;
  repo: string;
  skill: string;
  name: string;
}

export type Intent =
  | { kind: "newAgent"; projectId: number; trySkill?: TrySkill }
  | { kind: "newStation"; projectId: number }
  | { kind: "bestOf"; projectId: number }
  | { kind: "importTasks"; projectId: number }
  | { kind: "launchReady"; projectId: number }
  | { kind: "resumeAll"; projectId: number }
  | { kind: "night"; projectId: number }
  /** Modale « Nouvelle station » ; `stationId` : édition d'une station existante. */
  | { kind: "newStation"; projectId: number; stationId?: number };

export type IntentKind = Intent["kind"];

let pending: Intent[] = [];
let version = 0;
const listeners = new Set<() => void>();

const subscribe = (l: () => void) => {
  listeners.add(l);
  return () => {
    listeners.delete(l);
  };
};

export function emitIntent(intent: Intent): void {
  pending = [...pending, intent];
  version += 1;
  listeners.forEach((l) => l());
}

/** Exécute `handler` pour chaque intention `kind` du projet `projectId` (une seule fois chacune). */
export function useIntent<K extends IntentKind>(
  kind: K,
  projectId: number | null,
  handler: (intent: Extract<Intent, { kind: K }>) => void,
): void {
  const v = useSyncExternalStore(
    subscribe,
    () => version,
    () => version,
  );
  const ref = useRef(handler);
  useEffect(() => {
    ref.current = handler;
  });
  useEffect(() => {
    if (projectId === null) return;
    const mine = pending.filter((i) => i.kind === kind && i.projectId === projectId);
    if (mine.length === 0) return;
    pending = pending.filter((i) => !mine.includes(i));
    for (const i of mine) ref.current(i as Extract<Intent, { kind: K }>);
  }, [v, kind, projectId]);
}
