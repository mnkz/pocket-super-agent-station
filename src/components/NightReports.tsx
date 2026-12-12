import { useEffect } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useTranslation } from "react-i18next";
import { Check, ClipboardCopy, MoonStar } from "lucide-react";
import { formatTokens, formatUsd } from "../format";
import { useShares } from "../hooks/share";
import { useShareLabel } from "./CostShare";
import { nightReportsRes, type StoredNightReport } from "../hooks/night";
import { errMsg } from "../hooks/resource";
import { useToast } from "../hooks/useToast";
import "../night.css";

function duration(ms: number): string {
  const m = Math.round(ms / 60000);
  return m >= 60 ? `${Math.floor(m / 60)} h ${String(m % 60).padStart(2, "0")} min` : `${m} min`;
}

function ReportCard({ item }: { item: StoredNightReport }) {
  const { t, i18n } = useTranslation();
  const toast = useToast();
  const lng = i18n.language;
  const r = item.report;
  const share = useShares(r.spentUsd > 0 ? [{ key: "n", cliId: r.cli, projectId: r.projectId, usd: r.spentUsd }] : []).get("n");
  const shareLabel = useShareLabel();
  const spentText = share ? `${shareLabel(share)} (${formatUsd(r.spentUsd, lng)})` : formatUsd(r.spentUsd, lng);

  const dismiss = () =>
    void invoke<void>("night_report_dismiss", { id: item.id }).then(() => nightReportsRes.reload("unseen"));
  const exportMd = async () => {
    try {
      const md = await invoke<string>("night_report_export", { id: item.id, lang: lng.startsWith("en") ? "en" : "fr" });
      await navigator.clipboard.writeText(md);
      toast.success(t("night.report.exported"));
    } catch (e) {
      toast.error(`${t("night.report.exportFailed")} : ${errMsg(e)}`);
    }
  };

  return (
    <article className="night-report" data-testid="night-report" aria-label={`${t("night.report.title")} ${r.projectName}`}>
      <div className="night-report-head">
        <MoonStar size={16} aria-hidden="true" />
        <strong>
          {t("night.report.title")} · {r.projectName}
        </strong>
        <span className="muted small">{new Date(item.createdAt).toLocaleString(lng)}</span>
        <span className="night-badge small" data-testid="night-report-stop">
          {t(`night.report.stop.${r.stop}`)}
        </span>
      </div>
      <p data-testid="night-report-summary">
        {t("night.report.summary", { done: r.done, failed: r.failed, notStarted: r.notStarted })}
      </p>
      <p className="muted small mono">
        {t("night.report.cost", { usd: spentText, tokens: formatTokens(r.tokens, lng), duration: duration(r.durationMs) })}
      </p>
      <ul className="night-report-tasks">
        {r.tasks.map((x) => (
          <li key={x.extId} data-testid="night-report-task" data-outcome={x.outcome}>
            <span className="mono small muted">{x.extId}</span>
            <span>{x.title}</span>
            <span className="small">{t(`night.report.outcome.${x.outcome}`)}</span>
            {x.branch !== null && (
              <span className="mono small muted">
                {x.branch} · {t("night.report.diff", { files: x.files, ins: x.insertions, del: x.deletions })}
              </span>
            )}
          </li>
        ))}
      </ul>
      {r.alerts.length > 0 && (
        <ul className="night-report-alerts small" data-testid="night-report-alerts">
          {r.alerts.map((a, i) => (
            <li key={`${a.kind}-${a.subject}-${i}`}>{t(`night.report.alert.${a.kind}`, { subject: a.subject, value: a.value })}</li>
          ))}
        </ul>
      )}
      <div className="rules-bar">
        <button type="button" className="btn btn--soft" data-testid="night-report-export" onClick={() => void exportMd()}>
          <ClipboardCopy size={14} aria-hidden="true" />
          {t("night.report.export")}
        </button>
        <button type="button" className="btn btn--ghost" data-testid="night-report-dismiss" onClick={dismiss}>
          <Check size={14} aria-hidden="true" />
          {t("night.report.dismiss")}
        </button>
      </div>
    </article>
  );
}

/** Rapports de nuit non lus, en cartes sur l'Accueil. */
function NightReports() {
  const res = nightReportsRes.use("unseen");
  useEffect(() => {
    // Un rapport a pu arriver pendant que l'Accueil n'était pas affiché.
    void nightReportsRes.reload("unseen");
    const un = listen("night-reports-changed", () => void nightReportsRes.reload("unseen"));
    return () => {
      void un.then((fn) => fn());
    };
  }, []);
  const list = res.data ?? [];
  if (list.length === 0) return null;
  return (
    <div className="night-reports" data-testid="night-reports">
      {list.map((x) => (
        <ReportCard key={x.id} item={x} />
      ))}
    </div>
  );
}

export default NightReports;
