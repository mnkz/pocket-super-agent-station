import { Fragment, useState } from "react";
import { useTranslation } from "react-i18next";
import { ChevronDown, ChevronRight, Flame, RefreshCw } from "lucide-react";
import { agentsRes } from "../hooks/data";
import { formatDateTime, formatTokens } from "../format";
import { wasteRes, type SessionWaste } from "../hooks/waste";

const MAX_ROWS = 10;

interface Props {
  projectId: number;
  projectName: string;
}

function SessionDetail({ s }: { s: SessionWaste }) {
  const { t, i18n } = useTranslation();
  const fr = i18n.language.startsWith("fr");
  return (
    <ul className="waste-signals">
      {s.signals.map((g) => (
        <li key={g.kind} data-testid={`waste-signal-${g.kind}`}>
          <div className="waste-signal-head">
            <strong>{t(`waste.kinds.${g.kind}`)}</strong>
            <span className="mono small muted">
              {g.detail !== null && <>{g.detail} · </>}
              {t("waste.count", { count: g.count })} · {t("waste.approx", { value: formatTokens(g.wastedTokens, i18n.language) })}
            </span>
          </div>
          <p className="small">{fr ? g.adviceFr : g.adviceEn}</p>
        </li>
      ))}
    </ul>
  );
}

/** Top des sessions du projet par gaspillage estimé (métadonnées des journaux seulement). */
function WastePanel({ projectId, projectName }: Props) {
  const { t, i18n } = useTranslation();
  const lng = i18n.language;
  const [open, setOpen] = useState<boolean>(true);
  const [shown, setShown] = useState<string | null>(null);
  const report = wasteRes.use(open ? projectId : null);
  const agents = agentsRes.use(open ? projectId : null).data;
  const data = report.data;
  const rows = (data?.sessions ?? []).slice(0, MAX_ROWS);

  return (
    <div className="waste" data-testid="waste-panel">
      <div className="waste-head">
        <button
          type="button"
          className="usage-toggle"
          aria-expanded={open}
          aria-controls="waste-body"
          onClick={() => setOpen((o) => !o)}
        >
          {open ? <ChevronDown size={14} aria-hidden="true" /> : <ChevronRight size={14} aria-hidden="true" />}
          <Flame size={14} aria-hidden="true" />
          <h3 className="usage-h waste-title">{t("waste.title")}</h3>
        </button>
        {open && (
          <button
            type="button"
            className="icon-btn"
            title={t("waste.refresh")}
            aria-label={t("waste.refresh")}
            disabled={report.loading}
            onClick={() => void report.reload()}
          >
            <RefreshCw size={14} aria-hidden="true" />
          </button>
        )}
      </div>
      {open && (
        <div id="waste-body" className="waste-body">
          <p className="muted small">{t("waste.intro")}</p>
          {data === undefined && report.loading && (
            <div className="skeleton-list" role="status" aria-label={t("waste.loading")}>
              <span className="skeleton skeleton-line" />
            </div>
          )}
          {data === undefined && report.error !== "" && (
            <p role="alert" className="alert">{`${t("waste.loadFailed")} : ${report.error}`}</p>
          )}
          {data !== undefined && (
            <>
              <p className="small" data-testid="waste-summary">
                {t("waste.summary", {
                  sessions: data.analyzed,
                  wasted: formatTokens(data.wastedTokens, lng),
                  total: formatTokens(data.totalTokens, lng),
                })}
              </p>
              {rows.length === 0 ? (
                <p className="muted small">{t("waste.none")}</p>
              ) : (
                <table className="usage-table waste-table">
                  <thead>
                    <tr>
                      <th scope="col">{t("usage.sessionCols.start")}</th>
                      <th scope="col">{t("usage.sessionCols.who")}</th>
                      <th scope="col" className="num">{t("usage.sessionCols.tokens")}</th>
                      <th scope="col" className="num">{t("waste.cols.wasted")}</th>
                      <th scope="col">{t("waste.cols.signals")}</th>
                    </tr>
                  </thead>
                  <tbody>
                    {rows.map((s) => {
                      const key = `${s.cliId}/${s.sessionId}`;
                      const agent = s.agentId === null ? projectName : ((agents ?? []).find((a) => a.id === s.agentId)?.name ?? `#${s.agentId}`);
                      const isOpen = shown === key;
                      return (
                        <Fragment key={key}>
                          <tr
                            className={`waste-row waste-row--${s.severity}`}
                            data-testid="waste-row"
                            aria-expanded={isOpen}
                            tabIndex={0}
                            onClick={() => setShown(isOpen ? null : key)}
                            onKeyDown={(e) => {
                              if (e.key === "Enter" || e.key === " ") {
                                e.preventDefault();
                                setShown(isOpen ? null : key);
                              }
                            }}
                          >
                            <td>{formatDateTime(s.startedAt, lng)}</td>
                            <td>
                              <span className="mono">{s.cliId}</span> <span className="muted">{agent}</span>
                            </td>
                            <td className="num mono">{formatTokens(s.totalTokens, lng)}</td>
                            <td className="num mono">
                              <span className={`waste-sev waste-sev--${s.severity}`} title={t(`waste.severity.${s.severity}`)}>
                                {t("waste.approx", { value: formatTokens(s.wastedTokens, lng) })}
                              </span>
                            </td>
                            <td>
                              <span className="waste-chips">
                                {s.signals.map((g) => (
                                  <span key={g.kind} className="tag">{t(`waste.kinds.${g.kind}`)}</span>
                                ))}
                              </span>
                            </td>
                          </tr>
                          {isOpen && (
                            <tr className="waste-detail">
                              <td colSpan={5}>
                                <SessionDetail s={s} />
                              </td>
                            </tr>
                          )}
                        </Fragment>
                      );
                    })}
                  </tbody>
                </table>
              )}
              <p className="muted small">{t("waste.estimateNote")}</p>
            </>
          )}
        </div>
      )}
    </div>
  );
}

export default WastePanel;
