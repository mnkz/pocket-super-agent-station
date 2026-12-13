import { useEffect, useId, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { ArrowUpCircle, Loader2 } from "lucide-react";
import { useUpdateState, confirmAndInstall } from "../hooks/update";
import { useToast } from "../hooks/useToast";

interface Props {
  /** Agents en cours : l'installation les arrête. */
  running: number;
}

/** Élément de la barre d'état : mise à jour disponible, en téléchargement ou prête. Rien si à jour. */
function UpdateItem({ running }: Props) {
  const { t } = useTranslation();
  const toast = useToast();
  const [state] = useUpdateState();
  const [open, setOpen] = useState<boolean>(false);
  const [busy, setBusy] = useState<boolean>(false);
  const panelId = useId();
  const rootRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") setOpen(false);
    };
    const onDown = (e: MouseEvent) => {
      if (rootRef.current !== null && !rootRef.current.contains(e.target as Node)) setOpen(false);
    };
    document.addEventListener("keydown", onKey);
    document.addEventListener("mousedown", onDown);
    return () => {
      document.removeEventListener("keydown", onKey);
      document.removeEventListener("mousedown", onDown);
    };
  }, [open]);

  if (state === null) return null;
  if (state.status !== "available" && state.status !== "downloading" && state.status !== "ready") return null;

  const label =
    state.status === "available"
      ? t("update.bar.available", { version: state.version })
      : state.status === "downloading"
        ? t("update.bar.downloading", { version: state.version, percent: state.percent })
        : t("update.bar.ready", { version: state.version });

  const install = async () => {
    setBusy(true);
    const err = await confirmAndInstall(t, state.version, running);
    setBusy(false);
    if (err !== null) toast.error(`${t("update.installFailed")} : ${err}`);
  };

  return (
    <div className="update-item" ref={rootRef}>
      <button
        type="button"
        className="statusbar-item update-item-btn"
        data-testid="statusbar-update"
        aria-expanded={open}
        aria-controls={panelId}
        title={t("update.bar.open")}
        onClick={() => setOpen((v) => !v)}
      >
        {state.status === "downloading" ? (
          <Loader2 size={14} className="spin" aria-hidden="true" />
        ) : (
          <ArrowUpCircle size={14} aria-hidden="true" />
        )}
        <span>{label}</span>
      </button>
      {open && (
        <section id={panelId} className="update-panel" role="dialog" aria-label={t("update.panel.title")} data-testid="update-panel">
          <h3 className="update-panel-title">{t("update.panel.title")}</h3>
          <p className="small">
            {t("update.panel.versions", { version: state.version, current: state.current })}
          </p>
          {state.status === "downloading" && (
            <div
              className="update-progress"
              role="progressbar"
              aria-label={t("update.panel.downloading", { percent: state.percent })}
              aria-valuemin={0}
              aria-valuemax={100}
              aria-valuenow={state.percent}
            >
              <span className="update-progress-fill" style={{ width: `${state.percent}%` }} />
            </div>
          )}
          {state.status === "downloading" && (
            <p className="small muted">{t("update.panel.downloading", { percent: state.percent })}</p>
          )}
          {state.status === "ready" && <p className="small muted">{t("update.panel.readyHint")}</p>}
          <h4 className="update-panel-sub">{t("update.panel.notes")}</h4>
          <pre className="update-notes small" data-testid="update-notes">
            {state.notes ?? t("update.panel.noNotes")}
          </pre>
          {running > 0 && (
            <p className="small update-warn" role="note">
              {t("update.confirmAgents", { count: running })}
            </p>
          )}
          <div className="update-actions">
            <button type="button" className="btn btn--soft" onClick={() => setOpen(false)}>
              {t("update.panel.later")}
            </button>
            <button
              type="button"
              className="btn"
              data-testid="update-install"
              disabled={busy || state.status === "downloading"}
              aria-busy={busy}
              onClick={() => void install()}
            >
              {busy ? <Loader2 size={14} className="spin" aria-hidden="true" /> : null}{" "}
              {state.status === "ready" ? t("update.panel.restartNow") : t("update.panel.installRestart")}
            </button>
          </div>
        </section>
      )}
    </div>
  );
}

export default UpdateItem;
