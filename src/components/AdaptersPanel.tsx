import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { FilePlus, RefreshCw } from "lucide-react";
import { clisRes, settingsRes } from "../hooks/data";
import { errMsg } from "../hooks/resource";
import { useToast } from "../hooks/useToast";

interface AdapterError {
  file: string;
  line: number | null;
  field: string | null;
  message: string;
}

interface AdaptersState {
  dir: string;
  errors: AdapterError[];
  userIds: string[];
}

/** Adaptateurs de CLI déclaratifs : rechargement, nouveau modèle, erreurs de validation. */
export default function AdaptersPanel() {
  const { t } = useTranslation();
  const toast = useToast();
  const [state, setState] = useState<AdaptersState | null>(null);
  const [busy, setBusy] = useState<boolean>(false);

  useEffect(() => {
    invoke<AdaptersState>("adapters_state").then(setState).catch((e: unknown) => toast.error(errMsg(e)));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const reload = useCallback(async () => {
    setBusy(true);
    try {
      const next = await invoke<AdaptersState>("reload_adapters");
      setState(next);
      await Promise.all([settingsRes.reload("all"), clisRes.reload("all")]);
      toast.success(t("adapters.reloaded", { count: next.userIds.length }));
    } catch (e) {
      toast.error(`${t("adapters.reloadFailed")} : ${errMsg(e)}`);
    } finally {
      setBusy(false);
    }
  }, [t, toast]);

  const create = async () => {
    setBusy(true);
    try {
      await invoke<string>("new_adapter");
      toast.success(t("adapters.created"));
    } catch (e) {
      toast.error(`${t("adapters.createFailed")} : ${errMsg(e)}`);
    } finally {
      setBusy(false);
    }
  };

  const errors = state?.errors ?? [];
  return (
    <div className="adapters" role="group" aria-label={t("adapters.title")}>
      <span className="budget-title">{t("adapters.title")}</span>
      <p className="muted small">{t("adapters.hint")}</p>
      {state !== null && (
        <p className="muted small">
          <code>{state.dir}</code>
          {state.userIds.length > 0 && ` · ${t("adapters.loaded", { ids: state.userIds.join(", ") })}`}
        </p>
      )}
      <div className="adapters-actions">
        <button type="button" className="btn btn--soft" onClick={() => void create()} disabled={busy}>
          <FilePlus size={14} aria-hidden="true" /> {t("adapters.new")}
        </button>
        <button type="button" className="btn btn--soft" onClick={() => void reload()} disabled={busy} aria-busy={busy}>
          <RefreshCw size={14} aria-hidden="true" /> {t("adapters.reload")}
        </button>
      </div>
      {errors.length > 0 && (
        <ul className="adapters-errors" role="alert" aria-label={t("adapters.errors")}>
          {errors.map((e, i) => (
            <li key={`${e.file}-${i}`}>
              <strong>{e.file}</strong>
              {e.line !== null && ` ${t("adapters.line", { line: e.line })}`}
              {e.field !== null && ` · ${t("adapters.field")} ${e.field}`}
              {` : ${e.message}`}
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
