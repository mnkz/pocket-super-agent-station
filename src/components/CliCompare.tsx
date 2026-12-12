import { useTranslation } from "react-i18next";
import { Info } from "lucide-react";
import { clisRes } from "../hooks/data";
import { cliCompareRes, totalTokens, type CliPeriod, type CliRange, type CliRow } from "../hooks/usage";
import { formatTokens, formatUsd } from "../format";
import { quotaWindowLabel } from "./QuotaGauges";

const RANGES: readonly CliRange[] = ["today", "7d", "30d"];
/** Marques non connues de la liste des CLI : nom affiché tel quel. */
const BRAND: Record<string, string> = { opencode: "OpenCode" };

interface Props {
  range: CliRange;
  onRange?: (r: CliRange) => void;
}

function PeriodCell({ p, lng }: { p: CliPeriod; lng: string }) {
  const { t } = useTranslation();
  const tokens = totalTokens(p);
  if (tokens === 0) return <td className="num muted">—</td>;
  return (
    <td className="num">
      <span className="mono">{formatTokens(tokens, lng)}</span>
      <span className="cli-sub small muted mono">{p.costPartial ? t("usage.costUnknown") : formatUsd(p.costUsd, lng)}</span>
    </td>
  );
}

function QuotaCell({ row, name }: { row: CliRow; name: string }) {
  const { t, i18n } = useTranslation();
  if (row.quota.length === 0) {
    return (
      <td className="muted" title={t("usage.cli.noQuota")}>
        —
      </td>
    );
  }
  const pct = new Intl.NumberFormat(i18n.language, { style: "percent", maximumFractionDigits: 0 });
  return (
    <td>
      <ul className="cli-quota small mono" aria-label={t("usage.cli.quotaOf", { name })}>
        {row.quota.map((w) => (
          <li key={w.label} className={w.usedPercent >= 90 ? "cli-quota--high" : w.usedPercent >= 75 ? "cli-quota--warn" : ""}>
            <span className="muted">{quotaWindowLabel(w, t)}</span> {pct.format(Math.max(0, w.usedPercent) / 100)}
          </li>
        ))}
      </ul>
      {row.quotaStale && <span className="tag">{t("clis.quota.stale")}</span>}
    </td>
  );
}

/** Tableau compact : toutes les CLI côte à côte, tous projets confondus. */
function CliCompare({ range, onRange }: Props) {
  const { t, i18n } = useTranslation();
  const lng = i18n.language;
  const state = cliCompareRes.use(range);
  const clis = clisRes.use("all").data;
  const rows = state.data;
  const nameOf = (id: string): string => clis?.find((c) => c.id === id)?.name ?? BRAND[id] ?? id;

  return (
    <div className="cli-compare" aria-busy={state.loading && rows === undefined}>
      <div className="cli-compare-head">
        <p className="muted small">{t("usage.cli.hint")}</p>
        {onRange !== undefined && (
          <div className="seg" role="group" aria-label={t("usage.cli.range")}>
            {RANGES.map((r) => (
              <button key={r} type="button" aria-pressed={range === r} onClick={() => onRange(r)}>
                {t(r === "today" ? "usage.periods.today" : r === "7d" ? "usage.periods.week" : "usage.periods.month")}
              </button>
            ))}
          </div>
        )}
      </div>
      {rows === undefined && state.error !== "" && (
        <div className="empty-inline">
          <p role="alert" className="alert">{`${t("usage.cli.loadFailed")} : ${state.error}`}</p>
          <button type="button" className="btn btn--soft" onClick={() => void state.reload()}>
            {t("projects.retry")}
          </button>
        </div>
      )}
      {rows === undefined && state.error === "" && (
        <div className="skeleton-list" role="status" aria-label={t("usage.loading")}>
          <span className="skeleton skeleton-line" />
          <span className="skeleton skeleton-line" />
        </div>
      )}
      {rows !== undefined && (
        <div className="cli-table-wrap">
          <table className="usage-table cli-table">
            <thead>
              <tr>
                <th scope="col">{t("usage.cli.cols.cli")}</th>
                <th scope="col" className="num">{t("usage.periods.today")}</th>
                <th scope="col" className="num">{t("usage.periods.week")}</th>
                <th scope="col" className="num">{t("usage.periods.month")}</th>
                <th scope="col">{t("usage.cli.cols.quota")}</th>
                <th scope="col" className="num" title={t("usage.cli.avgHint")}>{t("usage.cli.cols.avg")}</th>
                <th scope="col" className="num" title={t("usage.cli.cacheHint")}>{t("usage.cli.cols.cache")}</th>
              </tr>
            </thead>
            <tbody>
              {rows.map((r) => {
                const name = nameOf(r.cliId);
                if (!r.tracked) {
                  const why = t(`usage.cli.reasons.${r.reason === "sqlite" || r.reason === "protobuf" ? r.reason : "other"}`);
                  return (
                    <tr key={r.cliId} className="cli-row--off">
                      <th scope="row" className="cli-name">{name}</th>
                      <td colSpan={6} title={why}>
                        <span className="tag tag--muted">{t("usage.cli.notTracked")}</span>{" "}
                        <Info size={12} className="cli-info" aria-label={why} role="img" />
                      </td>
                    </tr>
                  );
                }
                return (
                  <tr key={r.cliId}>
                    <th scope="row" className="cli-name">{name}</th>
                    <PeriodCell p={r.today} lng={lng} />
                    <PeriodCell p={r.week} lng={lng} />
                    <PeriodCell p={r.month} lng={lng} />
                    <QuotaCell row={r} name={name} />
                    <td className="num mono">
                      {r.avgCostUsd === null ? (
                        <span className="muted">—</span>
                      ) : (
                        <>
                          {rangePeriod(r, range).costPartial && r.avgCostUsd === 0 ? t("usage.costUnknown") : formatUsd(r.avgCostUsd, lng)}
                          <span className="cli-sub small muted">{t("usage.cli.sessions", { count: sessionsOf(r, range) })}</span>
                        </>
                      )}
                    </td>
                    <td className="num mono">
                      {r.cacheShare === null ? (
                        <span className="muted">—</span>
                      ) : (
                        new Intl.NumberFormat(lng, { style: "percent", maximumFractionDigits: 0 }).format(r.cacheShare)
                      )}
                    </td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
      )}
    </div>
  );
}

function rangePeriod(r: CliRow, range: CliRange): CliPeriod {
  return range === "today" ? r.today : range === "7d" ? r.week : r.month;
}

function sessionsOf(r: CliRow, range: CliRange): number {
  return rangePeriod(r, range).sessions;
}

export default CliCompare;
