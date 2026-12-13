import type { TFunction } from "i18next";
import { useTranslation } from "react-i18next";
import { formatReset } from "../format";
import type { CliInfo } from "../hooks/data";
import type { QuotaStatus, QuotaWindow } from "../hooks/usage";

export interface QuotaEntry {
  cli: CliInfo;
  quota: QuotaStatus;
}

/** CLI actives ayant des fenêtres de quota, ou Claude sans budget défini (fenêtres vides). */
export function quotaEntries(clis: readonly CliInfo[], quotas: readonly QuotaStatus[] | undefined): QuotaEntry[] {
  const out: QuotaEntry[] = [];
  for (const cli of clis) {
    const quota = quotas?.find((q) => q.cliId === cli.id && q.supported);
    if (quota === undefined || !cli.installed || !cli.enabled) continue;
    if (quota.windows.length > 0 || cli.id === "claude") out.push({ cli, quota });
  }
  return out;
}

export function gaugeLevel(percent: number): "ok" | "warn" | "high" {
  if (percent >= 90) return "high";
  if (percent >= 75) return "warn";
  return "ok";
}

interface Props {
  cliName: string;
  quota: QuotaStatus;
}

type WindowT = TFunction;

function windowLabel(w: QuotaWindow, t: WindowT): string | null {
  if (w.label === "5h" || w.windowMinutes === 300) return t("clis.quota.window.5h");
  if (w.label === "week" || w.windowMinutes === 10080) return t("clis.quota.window.week");
  return null;
}

/** Libellé court d'une fenêtre : `5 h`, `7 j`, ou sa durée en jours ou heures. */
export function quotaWindowLabel(w: QuotaWindow, t: WindowT): string {
  return (
    windowLabel(w, t) ??
    (w.windowMinutes >= 1440
      ? t("clis.quota.window.days", { count: Math.round(w.windowMinutes / 1440) })
      : t("clis.quota.window.hours", { count: Math.round(w.windowMinutes / 60) }))
  );
}

function QuotaGauges({ cliName, quota }: Props) {
  const { t, i18n } = useTranslation();
  return (
    <ul className="gauges">
      {quota.windows.map((w) => {
        const label = quotaWindowLabel(w, t);
        const pct = Math.max(0, Math.min(100, w.usedPercent));
        const reset = w.resetsAt === null ? "" : t("clis.quota.resets", { when: formatReset(w.resetsAt, i18n.language) });
        const pctText = new Intl.NumberFormat(i18n.language, { style: "percent", maximumFractionDigits: 0 }).format(pct / 100);
        return (
          <li key={w.label} className={`gauge gauge--${gaugeLevel(pct)}${quota.stale ? " gauge--stale" : ""}`}>
            <div className="gauge-top small">
              <span className="gauge-label">{label}</span>
              <span className="mono">{pctText}</span>
              {quota.stale && <span className="tag">{t("clis.quota.stale")}</span>}
            </div>
            <div
              className="gauge-track"
              role="progressbar"
              aria-label={t("clis.quota.gauge", { name: cliName, window: label })}
              aria-valuemin={0}
              aria-valuemax={100}
              aria-valuenow={Math.round(pct)}
            >
              <span className="gauge-fill" style={{ width: `${pct}%` }} />
            </div>
            {reset !== "" && <div className="gauge-reset small muted">{reset}</div>}
          </li>
        );
      })}
    </ul>
  );
}

export default QuotaGauges;
