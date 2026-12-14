import { useSyncExternalStore } from "react";

export interface ConfirmAsk {
  message: string;
  danger: boolean;
  resolve: (ok: boolean) => void;
}

let current: ConfirmAsk | null = null;
const listeners = new Set<() => void>();
const set = (v: ConfirmAsk | null) => {
  current = v;
  listeners.forEach((l) => l());
};

/** Confirmation affichée par le dialogue de l'app (ConfirmDialog), sans boîte native. */
export function askConfirm(message: string, danger = true): Promise<boolean> {
  current?.resolve(false);
  return new Promise<boolean>((resolve) => set({ message, danger, resolve }));
}

export function answerConfirm(ok: boolean): void {
  const c = current;
  set(null);
  c?.resolve(ok);
}

export function useConfirmAsk(): ConfirmAsk | null {
  return useSyncExternalStore(
    (l) => {
      listeners.add(l);
      return () => listeners.delete(l);
    },
    () => current,
    () => current,
  );
}
