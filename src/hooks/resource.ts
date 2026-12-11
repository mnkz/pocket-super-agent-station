import { useCallback, useEffect, useMemo, useSyncExternalStore } from "react";

export interface ResState<T> {
  data: T | undefined;
  /** Vrai tant qu'une requête est en vol (y compris un rechargement). */
  loading: boolean;
  error: string;
  /** Vrai une fois la première requête lancée. */
  started: boolean;
}

export interface Resource<K extends string | number, T> {
  /** Lit (et déclenche au besoin) la ressource ; une seule requête en vol par clé. */
  use: (key: K | null) => ResState<T> & { reload: () => Promise<void> };
  /** Recharge la ressource (force = true côté fetcher). */
  reload: (key: K) => Promise<void>;
  /** Toutes les données déjà chargées, toutes clés confondues. */
  useLoaded: () => T[];
  /** Lit l'état courant sans s'abonner. */
  peek: (key: K) => ResState<T>;
  /** Remplace la donnée en cache. */
  set: (key: K, data: T) => void;
}

const INITIAL = { data: undefined, loading: true, error: "", started: false } as const;
const NONE = { data: undefined, loading: false, error: "", started: true } as const;

export function errMsg(e: unknown): string {
  if (typeof e === "string") return e;
  if (e instanceof Error) return e.message;
  return String(e);
}

/**
 * Petit cache de données partagé : plusieurs composants qui lisent la même
 * clé ne déclenchent qu'une seule commande, et les données déjà connues
 * s'affichent tout de suite pendant un rechargement.
 */
export function createResource<K extends string | number, T>(
  fetcher: (key: K, force: boolean) => Promise<T>,
): Resource<K, T> {
  const states = new Map<K, ResState<T>>();
  const inflight = new Map<K, Promise<void>>();
  const listeners = new Set<() => void>();
  let version = 0;
  const emit = () => {
    version += 1;
    listeners.forEach((l) => l());
  };
  const subscribe = (l: () => void) => {
    listeners.add(l);
    return () => {
      listeners.delete(l);
    };
  };
  const get = (key: K): ResState<T> => states.get(key) ?? INITIAL;
  const put = (key: K, s: ResState<T>) => {
    states.set(key, s);
    emit();
  };

  const load = (key: K, force: boolean): Promise<void> => {
    const running = inflight.get(key);
    if (running !== undefined) return running;
    put(key, { ...get(key), loading: true, started: true });
    const p = fetcher(key, force)
      .then((data) => put(key, { data, loading: false, error: "", started: true }))
      .catch((e: unknown) => put(key, { ...get(key), loading: false, error: errMsg(e), started: true }))
      .finally(() => {
        inflight.delete(key);
      });
    inflight.set(key, p);
    return p;
  };

  return {
    use: (key) => {
      const state = useSyncExternalStore(
        subscribe,
        () => (key === null ? NONE : get(key)),
        () => (key === null ? NONE : get(key)),
      );
      useEffect(() => {
        if (key !== null && !get(key).started) void load(key, false);
      }, [key]);
      const reload = useCallback(() => (key === null ? Promise.resolve() : load(key, true)), [key]);
      return { ...(state as ResState<T>), reload };
    },
    reload: (key) => load(key, true),
    peek: get,
    useLoaded: () => {
      const v = useSyncExternalStore(
        subscribe,
        () => version,
        () => version,
      );
      // eslint-disable-next-line react-hooks/exhaustive-deps
      return useMemo(() => [...states.values()].flatMap((x) => (x.data === undefined ? [] : [x.data])), [v]);
    },
    set: (key, data) => put(key, { data, loading: false, error: "", started: true }),
  };
}
