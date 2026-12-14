import { useSyncExternalStore } from "react";

/** Mode « Avancé » : badges et panneaux experts. Désactivé par défaut, persisté en local. */
export const ADVANCED_STORAGE_KEY = "psas.advanced";

const listeners = new Set<() => void>();

function read(): boolean {
  try {
    return localStorage.getItem(ADVANCED_STORAGE_KEY) === "1";
  } catch {
    return false;
  }
}

export function setAdvanced(on: boolean): void {
  try {
    localStorage.setItem(ADVANCED_STORAGE_KEY, on ? "1" : "0");
  } catch {
    // Stockage indisponible : le mode reste à sa valeur précédente.
    return;
  }
  listeners.forEach((l) => l());
}

function subscribe(cb: () => void): () => void {
  listeners.add(cb);
  return () => {
    listeners.delete(cb);
  };
}

export function useAdvanced(): boolean {
  return useSyncExternalStore(subscribe, read);
}
