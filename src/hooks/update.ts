import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { ask } from "@tauri-apps/plugin-dialog";
import type { TFunction } from "i18next";
import type { UpdateStatus } from "./data";

/** État de mise à jour calculé par Rust, tenu à jour par l'événement `update-state`. */
export function useUpdateState(): [UpdateStatus | null, (s: UpdateStatus) => void] {
  const [state, setState] = useState<UpdateStatus | null>(null);
  useEffect(() => {
    let alive = true;
    invoke<UpdateStatus>("update_state")
      .then((s) => alive && setState((cur) => cur ?? s))
      .catch(() => undefined);
    const off = listen<UpdateStatus>("update-state", (e) => setState(e.payload));
    return () => {
      alive = false;
      void off.then((f) => f());
    };
  }, []);
  const set = useCallback((s: UpdateStatus) => setState(s), []);
  return [state, set];
}

/**
 * Demande confirmation (en prévenant des agents en cours qui seront arrêtés)
 * puis installe et redémarre. Renvoie une erreur lisible ou null.
 */
export async function confirmAndInstall(t: TFunction, version: string, running: number): Promise<string | null> {
  const msg =
    running > 0
      ? `${t("update.confirmAgents", { count: running })}\n\n${t("update.confirm", { version })}`
      : t("update.confirm", { version });
  if (!(await ask(msg, { kind: running > 0 ? "warning" : "info" }))) return null;
  try {
    await invoke<void>("update_install");
    return null;
  } catch (e) {
    return String(e);
  }
}
