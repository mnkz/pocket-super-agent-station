import { useCallback, useState } from "react";

/** Brouillons de saisie : mémoire du module + sessionStorage, pour survivre au démontage et au rechargement. */
const store = new Map<string, string>();
const PREFIX = "psas.draft:";

function load(key: string): string {
  const mem = store.get(key);
  if (mem !== undefined) return mem;
  try {
    const v = window.sessionStorage.getItem(PREFIX + key) ?? "";
    if (v !== "") store.set(key, v);
    return v;
  } catch {
    return "";
  }
}

function save(key: string, value: string): void {
  try {
    if (value === "") {
      store.delete(key);
      window.sessionStorage.removeItem(PREFIX + key);
    } else {
      store.set(key, value);
      window.sessionStorage.setItem(PREFIX + key, value);
    }
  } catch {
    // stockage indisponible : la mémoire du module suffit
  }
}

/**
 * Texte en cours de frappe, conservé par clé (contexte inclus : `chat:<projectId>`…).
 * `clear()` ne s'appelle qu'après un envoi réussi.
 */
export function useDraft(key: string): [string, (v: string) => void, () => void] {
  const [state, setState] = useState<{ key: string; value: string }>(() => ({ key, value: load(key) }));
  // Changement de clé (autre projet, autre ligne…) : on recharge pendant le rendu.
  let current = state;
  if (state.key !== key) {
    current = { key, value: load(key) };
    setState(current);
  }
  const set = useCallback(
    (v: string) => {
      setState({ key, value: v });
      save(key, v);
    },
    [key],
  );
  const clear = useCallback(() => {
    setState({ key, value: "" });
    save(key, "");
  }, [key]);
  return [current.value, set, clear];
}

const MARK = "\u0001";

/** Variante pour un brouillon « absent » (null) distinct d'un texte vide : null = pas de modification en cours. */
export function useNullableDraft(key: string): [string | null, (v: string | null) => void] {
  const [raw, setRaw] = useDraft(key);
  const value = raw.startsWith(MARK) ? raw.slice(MARK.length) : null;
  const set = useCallback((v: string | null) => setRaw(v === null ? "" : MARK + v), [setRaw]);
  return [value, set];
}
