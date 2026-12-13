import { useCallback, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { getCurrentWindow, type Window } from "@tauri-apps/api/window";

/** Fenêtre Tauri courante, ou null hors Tauri (navigateur, démo web). */
function currentWindow(): Window | null {
  if (typeof window === "undefined" || !("__TAURI_INTERNALS__" in window)) return null;
  try {
    return getCurrentWindow();
  } catch {
    return null;
  }
}

function openPalette(): void {
  window.dispatchEvent(new KeyboardEvent("keydown", { key: "k", ctrlKey: true, bubbles: true, cancelable: true }));
}

/** Barre de titre intégrée (la décoration native est retirée). */
export default function TitleBar() {
  const { t } = useTranslation();
  const [win] = useState<Window | null>(currentWindow);
  const [maximized, setMaximized] = useState<boolean>(false);

  useEffect(() => {
    if (!win) return;
    let alive = true;
    const sync = () => {
      win
        .isMaximized()
        .then((m) => {
          if (alive) setMaximized(m);
        })
        .catch(() => undefined);
    };
    sync();
    const unlisten = win.onResized(sync);
    return () => {
      alive = false;
      void unlisten.then((fn) => fn());
    };
  }, [win]);

  const toggle = useCallback(() => {
    if (win) void win.toggleMaximize();
  }, [win]);

  return (
    <div className="titlebar" data-tauri-drag-region onDoubleClick={toggle} data-testid="titlebar">
      <div className="titlebar-side" data-tauri-drag-region />
      <button
        type="button"
        className="titlebar-palette"
        onClick={openPalette}
        onDoubleClick={(e) => e.stopPropagation()}
        aria-label={t("titlebar.palette")}
        title={t("titlebar.palette")}
      >
        <svg width="12" height="12" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4" aria-hidden="true">
          <circle cx="7" cy="7" r="4.5" />
          <path d="M10.5 10.5 14 14" strokeLinecap="round" />
        </svg>
        <span>{t("palette.title")}</span>
        <kbd>Ctrl K</kbd>
      </button>
      <div className="titlebar-side titlebar-controls" data-tauri-drag-region onDoubleClick={(e) => e.stopPropagation()}>
        {win && (
          <>
            <button
              type="button"
              className="titlebar-btn"
              data-testid="tb-min"
              aria-label={t("titlebar.minimize")}
              title={t("titlebar.minimize")}
              onClick={() => void win.minimize()}
            >
              <svg width="10" height="10" viewBox="0 0 10 10" fill="none" stroke="currentColor" strokeWidth="1" aria-hidden="true">
                <path d="M0 5.5h10" />
              </svg>
            </button>
            <button
              type="button"
              className="titlebar-btn"
              data-testid="tb-max"
              aria-label={maximized ? t("titlebar.restore") : t("titlebar.maximize")}
              title={maximized ? t("titlebar.restore") : t("titlebar.maximize")}
              onClick={toggle}
            >
              {maximized ? (
                <svg width="10" height="10" viewBox="0 0 10 10" fill="none" stroke="currentColor" strokeWidth="1" aria-hidden="true">
                  <rect x="0.5" y="2.5" width="7" height="7" />
                  <path d="M2.5 2.5v-2h7v7h-2" />
                </svg>
              ) : (
                <svg width="10" height="10" viewBox="0 0 10 10" fill="none" stroke="currentColor" strokeWidth="1" aria-hidden="true">
                  <rect x="0.5" y="0.5" width="9" height="9" />
                </svg>
              )}
            </button>
            <button
              type="button"
              className="titlebar-btn titlebar-btn--close"
              data-testid="tb-close"
              aria-label={t("titlebar.close")}
              title={t("titlebar.close")}
              onClick={() => void win.close()}
            >
              <svg width="10" height="10" viewBox="0 0 10 10" fill="none" stroke="currentColor" strokeWidth="1" aria-hidden="true">
                <path d="M0.5 0.5l9 9M9.5 0.5l-9 9" />
              </svg>
            </button>
          </>
        )}
      </div>
    </div>
  );
}
