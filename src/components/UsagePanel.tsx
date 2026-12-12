import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { ChevronDown, ChevronRight, Gauge } from "lucide-react";
import { agentsRes, clisRes } from "../hooks/data";
import PaceLines from "./PaceLines";
import { paceRes, type CliPace } from "../hooks/live";
import CliCompare from "./CliCompare";
import WastePanel from "./WastePanel";
import QuotaGauges, { quotaEntries } from "./QuotaGauges";
import {
  periodKey,
  quotaRes,
  summaryRes,
  totalTokens,
  usageSessionsRes,
  type CliRange,
  type Period,
  type SessionUsage,
  type Totals,
} from "../hooks/usage";
import { formatDateTime, formatDuration, formatInt, formatTokens, formatUsd } from "../format";

const PERIODS: readonly Period[] = ["today", "week", "month"];
const MAX_SESSIONS = 30;
const CLI_RANGE: Record<Period, CliRange> = { today: "today", week: "7d", month: "30d" };

interface Props {
  onOpenSettings: () => void;
  projectId: number;
  projectName: string;
}

interface BarRow {
  key: string;
  label: string;
  tokens: number;
  totals: Totals;
}

function Bars({ rows }: { rows: BarRow[] }) {
  const { t, i18n } = useTranslation();
  const max = Math.max(1, ...rows.map((r) => r.tokens));
  return (
    <ul className="bars">
      {rows.map((r) => (
        <li key={r.key} className="bar-row">
          <span className="bar-label" title={r.label}>{r.label}</span>
          <span className="bar-track" aria-hidden="true">
            <span className="bar-fill" style={{ width: `${(r.tokens / max) * 100}%` }} />
          </span>
          <span className="bar-value mono small">
            {formatTokens(r.tokens, i18n.language)}
            {" · "}
            {r.totals.costPartial ? t("usage.costUnknown") : formatUsd(r.totals.costUsd, i18n.language)}
          </span>
        </li>
      ))}
    </ul>
  );
}

function PaceFor({ paces, cliId }: { paces: CliPace[] | undefined; cliId: string }) {
  const pace = paces?.find((p) => p.cliId === cliId);
  return pace === undefined ? null : <PaceLines pace={pace} />;
}

function QuotaSection({ onOpenSettings }: { onOpenSettings: () => void }) {
  const { t } = useTranslation();
  const entries = quotaEntries(clisRes.use("all").data ?? [], quotaRes.use("all").data);
  const paces = paceRes.use("all").data;
  return (
    <>
      {entries.map(({ cli, quota }) => (
        <div key={cli.id} className="usage-quota">
          <h3 className="usage-h">{cli.name}</h3>
          {quota.windows.length > 0 ? (
            <>
              <QuotaGauges cliName={cli.name} quota={quota} />
              <PaceFor paces={paces} cliId={cli.id} />
            </>
          ) : (
            <button type="button" className="link-btn small" onClick={onOpenSettings}>
              {t("clis.quota.setBudget")}
            </button>
          )}
        </div>
      ))}
    </>
  );
}

function UsagePanel({ projectId, projectName, onOpenSettings }: Props) {
  const { t, i18n } = useTranslation();
  const lng = i18n.language;
  const [open, setOpen] = useState<boolean>(true);
  const [period, setPeriod] = useState<Period>("week");
  const key = open ? periodKey(projectId, period) : null;
  const summary = summaryRes.use(key);
  const sessions = usageSessionsRes.use(key);
  const agents = agentsRes.use(open ? projectId : null).data;

  const agentRows = useMemo<BarRow[]>(() => {
    const names = new Map((agents ?? []).map((a) => [a.id, a.name]));
    const acc = new Map<number | null, { totals: Totals; tokens: number }>();
    for (const s of sessions.data ?? []) {
      const cur = acc.get(s.agentId);
      const next: Totals = cur?.totals ?? { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, costUsd: 0, costPartial: false };
      next.input += s.input;
      next.output += s.output;
      next.cacheRead += s.cacheRead;
      next.cacheWrite += s.cacheWrite;
      next.costUsd += s.costUsd;
      next.costPartial = next.costPartial || s.costPartial;
      acc.set(s.agentId, { totals: next, tokens: totalTokens(next) });
    }
    return [...acc.entries()]
      .map(([id, v]) => ({
        key: String(id),
        label: id === null ? t("usage.noAgent") : (names.get(id) ?? `#${id}`),
        tokens: v.tokens,
        totals: v.totals,
      }))
      .sort((a, b) => b.tokens - a.tokens);
  }, [sessions.data, agents, t]);

  const modelRows = useMemo<BarRow[]>(
    () =>
      (summary.data?.byModel ?? [])
        .map((m) => ({ key: `${m.cliId}/${m.model}`, label: m.model, tokens: totalTokens(m), totals: m }))
        .sort((a, b) => b.tokens - a.tokens),
    [summary.data],
  );

  const sorted = useMemo<SessionUsage[]>(
    () => [...(sessions.data ?? [])].sort((a, b) => b.startedAt - a.startedAt),
    [sessions.data],
  );

  const data = summary.data;
  const failed = (data === undefined && summary.error !== "") || (sessions.data === undefined && sessions.error !== "");
  const loading = data === undefined && summary.loading;
  const err = summary.error !== "" ? summary.error : sessions.error;
  const empty = data !== undefined && totalTokens(data) === 0;

  const cells: { id: string; label: string; value: string }[] =
    data === undefined
      ? []
      : [
          { id: "input", label: t("usage.totals.input"), value: formatInt(data.input, lng) },
          { id: "output", label: t("usage.totals.output"), value: formatInt(data.output, lng) },
          { id: "cacheRead", label: t("usage.totals.cacheRead"), value: formatInt(data.cacheRead, lng) },
          { id: "cacheWrite", label: t("usage.totals.cacheWrite"), value: formatInt(data.cacheWrite, lng) },
          {
            id: "cost",
            label: t("usage.totals.cost"),
            value: data.costPartial && data.costUsd === 0 ? t("usage.costUnknown") : t("usage.costApprox", { value: formatUsd(data.costUsd, lng) }),
          },
        ];

  return (
    <section className="usage" aria-label={t("usage.title")} aria-busy={loading}>
      <div className="usage-head">
        <button
          type="button"
          className="usage-toggle"
          aria-expanded={open}
          aria-controls="usage-body"
          title={t("usage.toggle")}
          onClick={() => setOpen((o) => !o)}
        >
          {open ? <ChevronDown size={14} aria-hidden="true" /> : <ChevronRight size={14} aria-hidden="true" />}
          <Gauge size={16} aria-hidden="true" />
          <h2 className="usage-title">{t("usage.title")}</h2>
        </button>
        {open && (
          <div className="seg" role="group" aria-label={t("usage.period")}>
            {PERIODS.map((p) => (
              <button key={p} type="button" aria-pressed={period === p} onClick={() => setPeriod(p)}>
                {t(`usage.periods.${p}`)}
              </button>
            ))}
          </div>
        )}
      </div>
      {open && (
        <div id="usage-body" className="usage-body">
          <QuotaSection onOpenSettings={onOpenSettings} />
          <h3 className="usage-h">{t("usage.cli.title")}</h3>
          <CliCompare range={CLI_RANGE[period]} />
          <WastePanel projectId={projectId} projectName={projectName} />
          {loading && (
            <div className="skeleton-list" role="status" aria-label={t("usage.loading")}>
              <span className="skeleton skeleton-line" />
              <span className="skeleton skeleton-line" />
            </div>
          )}
          {failed && (
            <div className="empty-inline">
              <p role="alert" className="alert">{`${t("usage.loadFailed")} : ${err}`}</p>
              <button
                type="button"
                className="btn btn--soft"
                onClick={() => {
                  void summary.reload();
                  void sessions.reload();
                }}
              >
                {t("projects.retry")}
              </button>
            </div>
          )}
          {data !== undefined && (
            <>
              <dl className="usage-totals">
                {cells.map((c) => (
                  <div key={c.id} className="usage-cell">
                    <dt>{c.label}</dt>
                    <dd className="mono">{c.value}</dd>
                  </div>
                ))}
              </dl>
              {data.costPartial && <p className="muted small">{t("usage.partialHint")}</p>}
              {empty ? (
                <p className="muted">{t("usage.empty")}</p>
              ) : (
                <div className="usage-cols">
                  <div>
                    <h3 className="usage-h">{t("usage.byAgent")}</h3>
                    <Bars rows={agentRows} />
                  </div>
                  <div>
                    <h3 className="usage-h">{t("usage.byModel")}</h3>
                    <Bars rows={modelRows} />
                  </div>
                </div>
              )}
              <h3 className="usage-h">{t("usage.sessions")}</h3>
              {sorted.length === 0 ? (
                <p className="muted small">{t("usage.sessionsEmpty")}</p>
              ) : (
                <>
                  <table className="usage-table">
                    <thead>
                      <tr>
                        <th scope="col">{t("usage.sessionCols.start")}</th>
                        <th scope="col">{t("usage.sessionCols.duration")}</th>
                        <th scope="col">{t("usage.sessionCols.who")}</th>
                        <th scope="col" className="num">{t("usage.sessionCols.tokens")}</th>
                        <th scope="col" className="num">{t("usage.sessionCols.cost")}</th>
                      </tr>
                    </thead>
                    <tbody>
                      {sorted.slice(0, MAX_SESSIONS).map((s) => {
                        const agent = s.agentId === null ? projectName : ((agents ?? []).find((a) => a.id === s.agentId)?.name ?? `#${s.agentId}`);
                        return (
                          <tr key={`${s.cliId}/${s.sessionId}`}>
                            <td>{formatDateTime(s.startedAt, lng)}</td>
                            <td className="mono">{formatDuration(s.endedAt - s.startedAt)}</td>
                            <td title={s.models.join(", ")}>
                              <span className="mono">{s.cliId}</span> <span className="muted">{agent}</span>
                            </td>
                            <td className="num mono">{formatTokens(totalTokens(s), lng)}</td>
                            <td className="num mono">
                              {s.costPartial ? t("usage.costUnknown") : formatUsd(s.costUsd, lng)}
                            </td>
                          </tr>
                        );
                      })}
                    </tbody>
                  </table>
                  {sorted.length > MAX_SESSIONS && (
                    <p className="muted small">{t("usage.sessionsMore", { count: sorted.length - MAX_SESSIONS })}</p>
                  )}
                </>
              )}
            </>
          )}
        </div>
      )}
    </section>
  );
}

export default UsagePanel;
