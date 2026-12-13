import { useState } from "react";
import { useTranslation } from "react-i18next";
import { Bot, PiggyBank, RefreshCw, Rocket, Wallet } from "lucide-react";
import { clisRes, type CliInfo } from "../hooks/data";
import { useToast } from "../hooks/useToast";
import { periodKey, quotaRes, summaryRes, type QuotaStatus } from "../hooks/usage";
import type { SessionInfo } from "../hooks/useSessions";
import { formatReset } from "../format";
import { useTodayShare } from "../hooks/share";
import { TodayCost } from "./CostShare";
import StatusDot from "./StatusDot";
import UpdateItem from "./UpdateItem";
import { gaugeLevel } from "./QuotaGauges";
import { paceTip } from "./PaceLines";
import { paceRes } from "../hooks/live";
import { savingsRes } from "../hooks/savings";

interface Props {
  sessions: SessionInfo[];
  onOpenCliSettings: () => void;
  onOpenSavings: () => void;
}

const shortName = (c: CliInfo): string => c.name.split(" ")[0] ?? c.name;

/** Fine barre de statut : détection des CLI d'agents, agents en cours et coût du jour. */
function StatusBar({ sessions, onOpenCliSettings, onOpenSavings }: Props) {
  const { t, i18n } = useTranslation();
  const toast = useToast();
  const { data, loading, error } = clisRes.use("all");
  const today = summaryRes.use(periodKey("all", "today")).data;
  const quotas = quotaRes.use("all").data;
  const paces = paceRes.use("all").data;
  const todayShare = useTodayShare(null);
  const savings = savingsRes.use("today").data;
  const [refreshing, setRefreshing] = useState<boolean>(false);
  const busy = loading || refreshing;
  const running = sessions.filter((s) => s.status === "running").length;

  const refresh = async () => {
    setRefreshing(true);
    await clisRes.reload("all");
    setRefreshing(false);
    const { error: err } = clisRes.peek("all");
    if (err === "") toast.success(t("clis.refreshed"));
    else toast.error(`${t("clis.refreshFailed")} : ${err}`);
  };

  const detail = (c: CliInfo): string => {
    const lines = [c.name];
    if (!c.installed) lines.push(t("statusbar.reason"), t("clis.notInstalled"));
    else {
      lines.push(`${t("statusbar.version")} : ${c.version ?? "?"}`);
      lines.push(`${t("statusbar.path")} : ${c.path ?? "?"}`);
      lines.push(`${t("statusbar.auth")} : ${t(`clis.auth.${c.auth}`)}`);
      if (!c.enabled) lines.push(`${t("statusbar.reason")} : ${t("clis.disabled")}`);
    }
    const quota = quotas?.find((q) => q.cliId === c.id && q.supported);
    if (quota !== undefined && quota.windows.length > 0) lines.push(quotaTip(quota));
    const pace = paces?.find((p) => p.cliId === c.id);
    if (pace !== undefined) lines.push(paceTip(pace, t, i18n.language));
    return lines.join("\n");
  };

  const pct = (w: { usedPercent: number }): number => Math.max(0, Math.min(100, w.usedPercent));
  const fiveHour = (q: QuotaStatus | undefined) => q?.windows.find((w) => w.label === "5h" || w.windowMinutes === 300) ?? q?.windows[0];
  const quotaTip = (q: QuotaStatus): string =>
    q.windows
      .map((w) => {
        const name =
          w.label === "5h" || w.windowMinutes === 300
            ? t("clis.quota.window.5h")
            : w.label === "week" || w.windowMinutes === 10080
              ? t("clis.quota.window.week")
              : w.windowMinutes >= 1440
                ? `${Math.round(w.windowMinutes / 1440)} j`
                : `${Math.round(w.windowMinutes / 60)} h`;
        const reset = w.resetsAt === null ? "" : ` · ${t("clis.quota.resets", { when: formatReset(w.resetsAt, i18n.language) })}`;
        return `${name} : ${Math.round(pct(w))} %${reset}`;
      })
      .join("\n");

  return (
    <footer className="statusbar" aria-label={t("statusbar.label")} aria-busy={busy}>
      <ul className="statusbar-clis">
        {(data ?? []).map((c) => {
          const active = c.installed && c.enabled;
          const quota = quotas?.find((q) => q.cliId === c.id && q.supported);
          const gauge = fiveHour(quota);
          const label = !c.installed ? t("clis.notInstalled") : !c.enabled ? t("clis.disabled") : t(`clis.auth.${c.auth}`);
          return (
            <li key={c.id}>
              <button
                type="button"
                className={active ? "statusbar-item" : "statusbar-item statusbar-item--off"}
                title={detail(c)}
                aria-label={`${c.name} : ${label}`}
                onClick={onOpenCliSettings}
              >
                {c.id === "agy" ? (
                  <Rocket size={14} className="cli-icon cli-icon--agy" aria-hidden="true" />
                ) : (
                  <Bot size={14} aria-hidden="true" />
                )}
                <span>{shortName(c)}</span>
                <StatusDot status={active ? c.auth : "none"} label={label} />
                {active && gauge !== undefined && (
                  <span
                    className={`statusbar-gauge gauge--${gaugeLevel(pct(gauge))}${quota?.stale === true ? " gauge--stale" : ""}`}
                    role="progressbar"
                    aria-label={t("clis.quota.gauge", { name: c.name, window: gauge.windowMinutes === 300 ? t("clis.quota.window.5h") : `${gauge.windowMinutes} min` })}
                    aria-valuemin={0}
                    aria-valuemax={100}
                    aria-valuenow={Math.round(pct(gauge))}
                  >
                    <span className="gauge-fill" style={{ width: `${pct(gauge)}%` }} />
                  </span>
                )}
              </button>
            </li>
          );
        })}
        {data === undefined && error !== "" && (
          <li role="alert" className="statusbar-err">{`${t("clis.refreshFailed")} : ${error}`}</li>
        )}
      </ul>
      <div className="statusbar-right">
        <UpdateItem running={running} />
        {running > 0 && (
          <span className="statusbar-stat" title={t("statusbar.running", { count: running })}>
            <span className="dot dot--running" aria-hidden="true" />
            {t("statusbar.running", { count: running })}
          </span>
        )}
        {savings !== undefined && (
          <button
            type="button"
            className="statusbar-item statusbar-savings"
            data-testid="statusbar-savings"
            title={t("statusbar.savingsOpen")}
            onClick={onOpenSavings}
          >
            <PiggyBank size={14} aria-hidden="true" />
            <span>
              {t("statusbar.savings", {
                quota:
                  savings.quotaPercent === null
                    ? t("statusbar.savingsQuotaNone")
                    : t("statusbar.savingsQuota", {
                        pct: `${savings.quotaPercent > 0 && savings.quotaPercent < 1 ? "<1" : Math.round(savings.quotaPercent)} %`,
                      }),
                pct:
                  savings.estimate === "ok" && savings.avoidedPct !== null
                    ? t("statusbar.savingsPct", { pct: Math.round(savings.avoidedPct) })
                    : t("statusbar.savingsNone"),
              })}
            </span>
          </button>
        )}
        {today !== undefined && (
          <span className="statusbar-stat mono" title={t("statusbar.cost")}>
            <Wallet size={14} aria-hidden="true" />
            <TodayCost usd={today.costUsd} today={todayShare} testId="statusbar-cost" />
            <span className="sr-only">{t("statusbar.cost")}</span>
          </span>
        )}
        <button
          type="button"
          className="statusbar-btn"
          disabled={busy}
          aria-label={refreshing ? t("clis.refreshing") : t("clis.refresh")}
          title={refreshing ? t("clis.refreshing") : t("clis.refresh")}
          onClick={() => void refresh()}
        >
          <RefreshCw size={14} className={busy ? "spin" : undefined} aria-hidden="true" />
        </button>
      </div>
    </footer>
  );
}

export default StatusBar;
