import { useEffect } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { Archive, X } from "lucide-react";
import { askDiscard, closeReportRes, listenCloseReport } from "../hooks/closeRequest";
import { agentsRes } from "../hooks/data";
import { errMsg } from "../hooks/resource";
import { useToast } from "../hooks/useToast";

/** Rapport de la dernière clôture : les agents gardés et pourquoi, avec « jeter et retirer ». */
function CloseReportCard({ projectId }: { projectId: number }) {
  const { t } = useTranslation();
  const toast = useToast();
  useEffect(listenCloseReport, []);
  const report = closeReportRes.use(projectId).data;
  const agents = agentsRes.use(projectId).data;
  // Un agent gardé puis retiré à la main n'a plus rien à signaler.
  const kept = (report?.kept ?? []).filter((k) => agents === undefined || agents.some((a) => a.id === k.id));
  if (report === null || report === undefined || kept.length === 0) return null;

  const discard = (id: number, name: string) =>
    askDiscard(id, name).catch((e: unknown) => toast.error(`${t("discard.failed")} : ${errMsg(e)}`));

  return (
    <section className="close-report" aria-label={t("closeReport.title")} data-testid="close-report">
      <header className="close-report-head">
        <span className="chat-done-title">
          <Archive size={14} aria-hidden="true" /> {t("closeReport.title")}
        </span>
        <span className="muted small">
          {t("chat.closeRequest.removed", { count: report.removed })} · {t("chat.closeRequest.kept", { count: kept.length })}
        </span>
        <button
          type="button"
          className="icon-btn"
          aria-label={t("closeReport.dismiss")}
          title={t("closeReport.dismiss")}
          onClick={() => void invoke("dismiss_close_report", { projectId })}
        >
          <X size={14} aria-hidden="true" />
        </button>
      </header>
      <ul className="close-report-list">
        {kept.map((k) => (
          <li key={k.id} className="close-report-row">
            <strong>{k.name}</strong>
            <span className="muted small">
              {t(`chat.closeRequest.${k.reason}` as "chat.closeRequest.unmerged")}
              {k.detail ? ` : ${k.detail}` : ""}
            </span>
            {k.reason !== "running" && (
              <button type="button" className="btn btn--soft btn--sm" data-testid={`discard-${k.id}`} onClick={() => void discard(k.id, k.name)}>
                {t("ctx.discard")}
              </button>
            )}
          </li>
        ))}
      </ul>
    </section>
  );
}

export default CloseReportCard;
