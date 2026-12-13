import { useTranslation } from "react-i18next";
import Bench from "./Bench";
import InfoTip from "./InfoTip";

/** Chiffres de docs/BENCH.md (runs 4 et 5, Claude Code, suite « shop »). */
const ROWS = [
  { key: "baseline", id: "baseline", cost: 0.254, gain: null, ok: "21/21" },
  { key: "lean", id: "lean", cost: 0.084, gain: -67, ok: "21/21" },
  { key: "leanSkills", id: "lean-skills", cost: 0.089, gain: -65, ok: "13/14" },
  { key: "effort", id: "lean-effort", cost: 0.072, gain: -72, ok: "21/21" },
  { key: "shortPrompt", id: "short-prompt", cost: 0.057, gain: -77, ok: "21/21" },
  { key: "light", id: "lean-effort-routed", cost: 0.053, gain: -79, ok: "21/21" },
  { key: "routed", id: "lean-effort-routed", cost: 0.02, gain: -92, ok: "14/14" },
] as const;

const CHART_KEYS = ["baseline", "lean", "effort", "routed"] as const;
const MAX_COST = 0.254;

/** Catégorie « Preuves » des paramètres : résumé simple, outil de lancement replié. */
export default function Proofs() {
  const { t, i18n } = useTranslation();
  const money = (n: number): string => `${n.toLocaleString(i18n.language, { minimumFractionDigits: 3, maximumFractionDigits: 3 })} $`;
  const rows = ROWS.map((r) => ({ ...r, name: t(`proofs.row.${r.key}.name`) }));
  return (
    <div className="proofs" data-testid="proofs">
      <div className="settings-block">
        <div className="proofs-head">
          <h3 className="settings-h">{t("proofs.headline")}</h3>
        </div>
        <p className="proofs-lead muted">{t("proofs.lead")}</p>
        <ul className="proofs-chart" aria-label={t("proofs.chart.label")}>
          {CHART_KEYS.map((k) => {
            const r = rows.find((x) => x.key === k);
            if (r === undefined) return null;
            return (
              <li key={k} className="proofs-bar">
                <span>{r.name}</span>
                <span className="proofs-bar-track" aria-hidden="true">
                  <span className="proofs-bar-fill" style={{ width: `${Math.max(2, (r.cost / MAX_COST) * 100)}%` }} />
                </span>
                <span className="mono">{money(r.cost)}</span>
              </li>
            );
          })}
        </ul>
        <table className="proofs-table" data-testid="proofs-table">
          <thead>
            <tr>
              <th scope="col">{t("proofs.table.setting")}</th>
              <th scope="col" className="num">
                {t("proofs.table.cost")} <InfoTip>{t("proofs.tip.cost")}</InfoTip>
              </th>
              <th scope="col" className="num">{t("proofs.table.gain")}</th>
              <th scope="col" className="num">
                {t("proofs.table.success")} <InfoTip>{t("proofs.tip.success")}</InfoTip>
              </th>
            </tr>
          </thead>
          <tbody>
            {rows.map((r, i) => (
              <tr key={`${r.key}-${i}`}>
                <th scope="row">
                  {r.name}{" "}
                  <InfoTip label={t("proofs.table.info", { name: r.name })}>
                    {t(`proofs.row.${r.key}.what`)} <code>{r.id}</code>
                  </InfoTip>
                </th>
                <td className="num mono">{money(r.cost)}</td>
                <td className="num mono">{r.gain === null ? "—" : `${r.gain} %`}</td>
                <td className="num mono">{r.ok}</td>
              </tr>
            ))}
          </tbody>
        </table>
        <p className="muted small">{t("proofs.source")}</p>
        <details className="proofs-notes-wrap">
          <summary>{t("proofs.notes.title")}</summary>
          <ul className="proofs-notes small">
            <li>{t("proofs.notes.one")}</li>
            <li>{t("proofs.notes.two")}</li>
            <li>{t("proofs.notes.three")}</li>
          </ul>
        </details>
      </div>
      <details className="settings-block proofs-advanced" data-testid="proofs-advanced">
        <summary>{t("proofs.advanced.title")}</summary>
        <div className="proofs-advanced-body">
          <p className="muted small">{t("proofs.advanced.hint")}</p>
          <Bench embedded />
        </div>
      </details>
    </div>
  );
}
