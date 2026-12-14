import { useEffect, useRef } from "react";
import { useTranslation } from "react-i18next";
import "../palette.css";
import { cancelDiscard, confirmDiscard, useDiscardAsk } from "../hooks/closeRequest";
import { errMsg } from "../hooks/resource";
import { useToast } from "../hooks/useToast";

/** Confirmation avant de jeter les fichiers d'un agent gardé : la liste vient de Rust. */
function DiscardDialog() {
  const ask = useDiscardAsk();
  const { t } = useTranslation();
  const toast = useToast();
  const ref = useRef<HTMLDivElement>(null);
  const open = ask !== null;

  useEffect(() => {
    if (!open) return;
    ref.current?.focus();
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.preventDefault();
      e.stopPropagation();
      cancelDiscard();
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [open]);

  if (ask === null) return null;
  const more = ask.preview.total - ask.preview.files.length;
  const run = () => {
    confirmDiscard(ask.agentId)
      .then(() => toast.success(t("discard.done", { name: ask.name })))
      .catch((e: unknown) => toast.error(`${t("discard.failed")} : ${errMsg(e)}`));
  };

  return (
    <div
      className="palette-backdrop"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) cancelDiscard();
      }}
    >
      <div ref={ref} className="palette discard-dialog" role="dialog" aria-modal="true" aria-labelledby="discard-title" tabIndex={-1} data-testid="discard-dialog">
        <h2 className="shortcuts-title" id="discard-title">
          {t("discard.title", { name: ask.name })}
        </h2>
        <p className="muted small">{t("discard.body")}</p>
        {ask.preview.files.length > 0 && (
          <ul className="mono small">
            {ask.preview.files.map((f) => (
              <li key={f}>{f}</li>
            ))}
            {more > 0 && <li>{t("discard.more", { count: more })}</li>}
          </ul>
        )}
        {ask.preview.unmerged > 0 && <p className="small">{t("discard.unmerged", { count: ask.preview.unmerged })}</p>}
        <div className="chat-done-actions">
          <button type="button" className="btn btn--soft btn--sm" data-testid="discard-confirm" onClick={run}>
            {t("discard.confirm")}
          </button>
          <button type="button" className="btn btn--soft btn--sm" onClick={cancelDiscard}>
            {t("chat.newRequest.cancel")}
          </button>
        </div>
      </div>
    </div>
  );
}

export default DiscardDialog;
