import { useState } from "react";
import { useTranslation } from "react-i18next";
import { ArrowLeft } from "lucide-react";
import { formatUsd } from "../format";
import {
  savingsRes,
  type DaySavings,
  type GroupSavings,
  type SavingsRange,
  type SavingsSummary,
} from "../hooks/savings";
import InfoTip from "./InfoTip";

const RANGES: readonly SavingsRange[] = ["today", "7d", "30d"];

interface Props {
  onClose: () => void;
}

/** Barres par jour : coût réel plein, part évitée estimée en clair au-dessus. */
function DayChart({ daily, lng }: { daily: readonly DaySavings[]; lng: string }) {
  const { t } = useTranslation();
  const max = Math.max(0.0001, ...daily.map((d) => d.costUsd + d.avoidedUsd));
  return (
    <div className="savings-plot">
      <div className="savings-axis small muted mono" aria-hidden="true">
        <span>{formatUsd(max, lng)}</span>
        <span>{formatUsd(max / 2, lng)}</span>
        <span>{formatUsd(0, lng)}</span>
      </div>
    <div className="savings-chart" role="img" aria-label={t("savings.chart.label")}>
      {daily.map((d) => (
        <div
          key={d.day}
          className="savings-col"
          title={t("savings.chart.day", {
            day: d.day,
            spent: formatUsd(d.costUsd, lng),
            avoided: formatUsd(d.avoidedUsd, lng),
          })}
        >
          <div className="savings-bars">
            <div className="savings-stack" style={{ height: `${((d.costUsd + d.avoidedUsd) / max) * 100}%` }}>
              {daily.length <= 10 && (
                <span className="savings-val small mono">{formatUsd(d.costUsd + d.avoidedUsd, lng)}</span>
              )}
              <span className="savings-avoided" style={{ flex: d.avoidedUsd }} />
              <span className="savings-spent" style={{ flex: d.costUsd }} />
            </div>
          </div>
          <span className="savings-day small muted">{d.day.slice(5)}</span>
        </div>
      ))}
    </div>
    </div>
  );
}

function GroupTable({ title, empty, rows, lng, estimated }: { title: string; empty: string; rows: readonly GroupSavings[]; lng: string; estimated: boolean }) {
  const { t } = useTranslation();
  return (
    <section className="savings-block">
      <h3>{title}</h3>
      {rows.length === 0 ? (
        <p className="muted small">{empty}</p>
      ) : (
        <table className="savings-table">
          <thead>
            <tr>
              <th scope="col">{t("savings.col.name")}</th>
              <th scope="col">{t("savings.col.spent")}</th>
              <th scope="col">{t("savings.col.avoided")}</th>
            </tr>
          </thead>
          <tbody>
            {rows.map((r) => (
              <tr key={r.id ?? "none"}>
                <td>{r.name ?? t("savings.other")}</td>
                <td className="mono">{formatUsd(r.costUsd, lng)}</td>
                <td className="mono">{estimated ? `≈ ${formatUsd(r.avoidedUsd, lng)}` : "—"}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </section>
  );
}

function Body({ s, lng }: { s: SavingsSummary; lng: string }) {
  const { t } = useTranslation();
  const estimated = s.estimate === "ok";
  return (
    <>
      <div className="dash-tiles savings-tiles">
        <div className="dash-tile" data-testid="savings-quota">
          <span className="dash-tile-label small">{t("savings.tile.quota")}</span>
          <strong className="dash-num">
            {s.quotaPercent === null ? "—" : `${s.quotaPercent < 1 && s.quotaPercent > 0 ? "<1" : Math.round(s.quotaPercent)} %`}
          </strong>
          <span className="dash-hint small muted">
            {s.quotaPercent === null ? t("savings.tile.quotaNone") : t("savings.tile.quotaHint")}
          </span>
        </div>
        <div className="dash-tile" data-testid="savings-spent">
          <span className="dash-tile-label small">{t("savings.tile.spent")}</span>
          <strong className="dash-num">{formatUsd(s.costUsd, lng)}</strong>
          <span className="dash-hint small muted">{s.costPartial ? t("savings.tile.partial") : " "}</span>
        </div>
        <div className="dash-tile" data-testid="savings-avoided">
          <span className="dash-tile-label small">{t("savings.tile.avoided")}</span>
          <strong className="dash-num">
            {s.avoidedUsd === null ? "—" : estimated ? `≈ ${formatUsd(s.avoidedUsd, lng)}` : formatUsd(0, lng)}
          </strong>
          <span className="dash-hint small muted">
            {s.estimate === "ok" && s.avoidedPct !== null
              ? t("savings.tile.avoidedHint", { pct: Math.round(s.avoidedPct) })
              : t(`savings.estimate.${s.estimate}`)}
          </span>
        </div>
      </div>

      <section className="savings-block">
        <h3>{t("savings.chart.title")}</h3>
        <p className="muted small savings-legend">
          <span className="savings-key savings-key--spent" aria-hidden="true" /> {t("savings.chart.spent")}
          <span className="savings-key savings-key--avoided" aria-hidden="true" /> {t("savings.chart.avoided")}
        </p>
        <DayChart daily={s.daily} lng={lng} />
      </section>

      <section className="savings-block">
        <h3>{t("savings.levers.title")}</h3>
        <table className="savings-table" data-testid="savings-levers">
          <thead>
            <tr>
              <th scope="col">{t("savings.levers.setting")}</th>
              <th scope="col">{t("savings.levers.what")}</th>
              <th scope="col">{t("savings.levers.gain")}</th>
            </tr>
          </thead>
          <tbody>
            {s.levers.map((l) => (
              <tr key={l.id}>
                <td>
                  {t(`savings.lever.${l.id}.name`)}{" "}
                  <span className={l.active ? "tag savings-badge" : "tag tag--off savings-badge"}>{l.active ? t("savings.on") : t("savings.off")}</span>
                </td>
                <td>{t(`savings.lever.${l.id}.what`)}</td>
                <td>
                  {l.benchGainPct === null ? (
                    <span className="muted">{t("savings.notMeasured")}</span>
                  ) : (
                    <>
                      {t("savings.levers.benchGain", { pct: Math.round(l.benchGainPct) })}
                      <br />
                      <span className="muted small mono">
                        {l.avoidedUsd === null || !l.active ? "—" : `≈ ${formatUsd(l.avoidedUsd, lng)}`}
                      </span>
                    </>
                  )}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </section>

      <div className="savings-split">
        <GroupTable title={t("savings.byProject")} empty={t("savings.noData")} rows={s.byProject} lng={lng} estimated={estimated} />
        <GroupTable title={t("savings.byAgent")} empty={t("savings.noData")} rows={s.byAgent} lng={lng} estimated={estimated} />
      </div>
    </>
  );
}

/** Page Économies : lecture seule, ouverte depuis la barre d'état. */
function Savings({ onClose }: Props) {
  const { t, i18n } = useTranslation();
  const [range, setRange] = useState<SavingsRange>("7d");
  const { data, error } = savingsRes.use(range);
  return (
    <section className="savings" aria-labelledby="savings-title" data-testid="savings-page">
      <header className="savings-head">
        <button type="button" className="btn btn--ghost btn--sm" onClick={onClose}>
          <ArrowLeft size={14} aria-hidden="true" /> {t("savings.back")}
        </button>
        <h2 id="savings-title">{t("savings.title")}</h2>
        <InfoTip label={t("savings.method.label")} testId="savings-info">
          <p>{t("savings.method.measured")}</p>
          <p>{t("savings.method.estimate")}</p>
          <p className="muted">{t("savings.method.limits")}</p>
        </InfoTip>
        <div className="savings-ranges" role="group" aria-label={t("savings.range.label")}>
          {RANGES.map((r) => (
            <button
              key={r}
              type="button"
              className="btn btn--sm"
              aria-pressed={range === r}
              onClick={() => setRange(r)}
            >
              {t(`savings.range.${r}`)}
            </button>
          ))}
        </div>
      </header>
      <p className="muted small">{t("savings.intro")}</p>
      {data === undefined ? (
        <p role={error === "" ? "status" : "alert"}>{error === "" ? t("savings.loading") : `${t("savings.failed")} : ${error}`}</p>
      ) : (
        <Body s={data} lng={i18n.language} />
      )}
    </section>
  );
}

export default Savings;
