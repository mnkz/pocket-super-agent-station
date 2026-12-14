import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Bell, X } from "lucide-react";
import { alertsRes, type Alert, type AlertKind } from "../hooks/alerts";

/** Alertes qui portent sur une décision : un clic ouvre la carte correspondante. */
const DECISION_KINDS: readonly AlertKind[] = ["ask", "trust", "permission", "conflict"];

/** Cloche d'en-tête : nombre d'alertes non lues et panneau d'historique. */
function AlertsBell({ onOpen }: { onOpen: (a: Alert) => void }) {
  const { t, i18n } = useTranslation();
  const res = alertsRes.use("all");
  const alerts = res.data ?? [];
  const [open, setOpen] = useState<boolean>(false);
  const [seenId, setSeenId] = useState<number>(0);
  const rootRef = useRef<HTMLDivElement>(null);
  const newest = alerts[0]?.id ?? 0;
  const unread = open ? 0 : alerts.filter((a) => a.id > seenId).length;

  const toggle = () => {
    setSeenId(newest);
    setOpen((o) => !o);
  };

  useEffect(() => {
    if (!open) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        setSeenId(newest);
        setOpen(false);
      }
    };
    const onDown = (e: MouseEvent) => {
      if (rootRef.current !== null && e.target instanceof Node && !rootRef.current.contains(e.target)) {
        setSeenId(newest);
        setOpen(false);
      }
    };
    document.addEventListener("keydown", onKey);
    document.addEventListener("mousedown", onDown);
    return () => {
      document.removeEventListener("keydown", onKey);
      document.removeEventListener("mousedown", onDown);
    };
  }, [open, newest]);

  const time = (ts: number): string =>
    new Date(ts).toLocaleTimeString(i18n.language, { hour: "2-digit", minute: "2-digit", second: "2-digit" });

  return (
    <div className="bell" ref={rootRef}>
      <button
        type="button"
        className="icon-btn bell-btn"
        aria-label={unread > 0 ? `${t("alerts.bell")} (${t("alerts.unread", { count: unread })})` : t("alerts.bell")}
        title={t("alerts.bell")}
        aria-expanded={open}
        onClick={toggle}
      >
        <Bell size={15} aria-hidden="true" />
        {unread > 0 && <span className="bell-count mono">{unread > 99 ? "99+" : unread}</span>}
      </button>
      {open && (
        <section className="bell-panel" aria-label={t("alerts.title")}>
          <header className="bell-head">
            <h2 className="bell-title">{t("alerts.title")}</h2>
            <button type="button" className="icon-btn" aria-label={t("alerts.close")} onClick={toggle}>
              <X size={13} aria-hidden="true" />
            </button>
          </header>
          {res.error !== "" && <p role="alert" className="alert alert--inline">{`${t("alerts.loadFailed")} : ${res.error}`}</p>}
          {alerts.length === 0 ? (
            <p className="muted small bell-empty">{t("alerts.empty")}</p>
          ) : (
            <ul className="bell-list">
              {alerts.map((a) => (
                <li key={a.id} className={a.failed ? "bell-item bell-item--failed" : "bell-item"}>
                  <span className="mono small muted">{time(a.ts)}</span>
                  <span className="bell-meta small">
                    <strong>{a.agent}</strong> · <span className="muted">{t(`alerts.kind.${a.kind}`)}</span>
                  </span>
                  <span className="bell-msg small">{a.message}</span>
                  {a.agentId !== null && DECISION_KINDS.includes(a.kind) && (
                    <button
                      type="button"
                      className="btn btn--soft btn--sm bell-open"
                      data-testid="bell-open"
                      onClick={() => {
                        setOpen(false);
                        onOpen(a);
                      }}
                    >
                      {t("alerts.open")}
                    </button>
                  )}
                </li>
              ))}
            </ul>
          )}
        </section>
      )}
    </div>
  );
}

export default AlertsBell;
