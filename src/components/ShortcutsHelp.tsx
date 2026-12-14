import { Fragment, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import "../palette.css";
import { SHORTCUTS, comboKeys, useShortcuts } from "../shortcuts";

/** Fenêtre « Raccourcis clavier », générée depuis la table des raccourcis. Ctrl+/ ouvre et ferme. */
function ShortcutsHelp() {
  const [open, setOpen] = useState<boolean>(false);
  useShortcuts({ help: () => setOpen((v) => !v) });
  return open ? <HelpDialog onClose={() => setOpen(false)} /> : null;
}

function HelpDialog({ onClose }: { onClose: () => void }) {
  const { t } = useTranslation();
  const ref = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const previous = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    ref.current?.focus();
    // Capture : Échap ferme cette fenêtre avant tout autre usage de la touche.
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.preventDefault();
      e.stopPropagation();
      onClose();
    };
    window.addEventListener("keydown", onKey, true);
    return () => {
      window.removeEventListener("keydown", onKey, true);
      if (previous !== null && previous.isConnected) previous.focus();
    };
  }, [onClose]);

  return (
    <div
      className="palette-backdrop"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div
        ref={ref}
        className="palette"
        role="dialog"
        aria-modal="true"
        aria-labelledby="shortcuts-title"
        tabIndex={-1}
        data-testid="shortcuts-help"
      >
        <h2 className="shortcuts-title" id="shortcuts-title">
          {t("shortcuts.title")}
        </h2>
        <ul className="shortcuts-list">
          {SHORTCUTS.map((s) => (
            <li key={s.id} className="shortcuts-row">
              <span>{t(s.labelKey)}</span>
              <span className="shortcuts-keys">
                {s.combos.map((c, ci) => (
                  <Fragment key={ci}>
                    {ci > 0 && <span aria-hidden="true">/</span>}
                    {comboKeys(c).map((k, ki) => (
                      <kbd key={ki}>{k}</kbd>
                    ))}
                  </Fragment>
                ))}
              </span>
            </li>
          ))}
        </ul>
        <div className="palette-foot" aria-hidden="true">
          <span>
            <kbd>Esc</kbd> {t("palette.close")}
          </span>
        </div>
      </div>
    </div>
  );
}

export default ShortcutsHelp;
