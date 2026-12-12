import { invoke } from "@tauri-apps/api/core";
import { ask } from "@tauri-apps/plugin-dialog";
import { useCallback, useState } from "react";
import { useTranslation } from "react-i18next";
import { errMsg } from "./resource";
import { stationRes, updateStation } from "./station";
import { useToast } from "./useToast";

export interface TrustApi {
  busy: boolean;
  /** Envoie la séquence d'acceptation, puis propose de mémoriser le réglage du projet. */
  accept: (projectId: number, sessionId: number) => Promise<void>;
}

/** Bouton « Faire confiance au dépôt » : accepte l'écran de confiance de la CLI. */
export function useTrust(): TrustApi {
  const { t } = useTranslation();
  const toast = useToast();
  const [busy, setBusy] = useState(false);
  const accept = useCallback(
    async (projectId: number, sessionId: number) => {
      setBusy(true);
      try {
        await invoke("trust_accept_terminal", { id: sessionId });
        toast.success(t("trust.accepted"));
        const known = stationRes.peek(projectId).data?.trustRepo;
        const current = known ?? (await invoke<{ trustRepo: boolean }>("get_project_settings", { projectId })).trustRepo;
        if (!current) {
          const remember = await ask(t("trust.rememberBody"), {
            title: t("trust.rememberTitle"),
            kind: "info",
            okLabel: t("trust.rememberOk"),
            cancelLabel: t("trust.rememberCancel"),
          });
          if (remember) await updateStation(projectId, { trustRepo: true });
        }
      } catch (e) {
        toast.error(`${t("trust.failed")} : ${errMsg(e)}`);
      } finally {
        setBusy(false);
      }
    },
    [t, toast],
  );
  return { busy, accept };
}
