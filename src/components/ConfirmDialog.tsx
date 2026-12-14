import { useEffect, useRef } from "react";
import { useTranslation } from "react-i18next";
import "../palette.css";
import { answerConfirm, useConfirmAsk } from "../hooks/confirm";

/** Confirmation générique dans l'esprit de DiscardDialog (les boîtes natives bloquent l'automatisation). */
function ConfirmDialog() {
  const ask = useConfirmAsk();
  const { t } = useTranslation();
  const ref = useRef<HTMLDivElement>(null);
  const open = ask !== null;

  useEffect(() => {
    if (!open) return;
    ref.current?.focus();
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.preventDefault();
      e.stopPropagation();
      answerConfirm(false);
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [open]);

  if (ask === null) return null;
  return (
    <div
      className="palette-backdrop"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) answerConfirm(false);
      }}
    >
      <div ref={ref} className="palette discard-dialog" role="alertdialog" aria-modal="true" aria-labelledby="confirm-msg" tabIndex={-1} data-testid="confirm-dialog">
        <p id="confirm-msg" className="small">
          {ask.message}
        </p>
        <div className="chat-done-actions">
          <button type="button" className={`btn btn--sm ${ask.danger ? "btn--soft" : "btn--primary"}`} data-testid="confirm-ok" onClick={() => answerConfirm(true)}>
            {t("confirmDialog.ok")}
          </button>
          <button type="button" className="btn btn--soft btn--sm" data-testid="confirm-cancel" onClick={() => answerConfirm(false)}>
            {t("confirmDialog.cancel")}
          </button>
        </div>
      </div>
    </div>
  );
}

export default ConfirmDialog;
