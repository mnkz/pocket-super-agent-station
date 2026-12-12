import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { Check, Grid3x3, Star } from "lucide-react";
import { formatTokens, formatUsd } from "../format";
import type { BenchMatrix as Matrix, MatrixPlan } from "../hooks/bench";
import { settingsRes } from "../hooks/data";
import { profilesRes } from "../hooks/profiles";
import { errMsg } from "../hooks/resource";
import { useToast } from "../hooks/useToast";

interface Props {
  matrices: Matrix[];
  runId: number | null;
  cliName: (id: string) => string;
  disabled: boolean;
}

/** Vue « Matrice » : classe d'agent × modèle, recommandation et application aux profils. */
function BenchMatrix({ matrices, runId, cliName, disabled }: Props) {
  const { t, i18n } = useTranslation();
  const toast = useToast();
  const lng = i18n.language;
  const [plan, setPlan] = useState<MatrixPlan | null>(null);
  const [busy, setBusy] = useState<boolean>(false);

  const secs = (ms: number): string =>
    `${new Intl.NumberFormat(lng, { maximumFractionDigits: 1, minimumFractionDigits: 1 }).format(ms / 1000)} s`;
  const target = (kind: string, id: string): string =>
    kind === "profile" ? t(`bench.matrix.role.${id}`, { defaultValue: id }) : t(`bench.matrix.tier.${id}`, { defaultValue: id });

  const preview = async (cliId: string) => {
    setBusy(true);
    try {
      setPlan(await invoke<MatrixPlan>("bench_matrix_plan", { runId, cliId }));
    } catch (e) {
      toast.error(`${t("bench.matrix.applyFailed")} : ${errMsg(e)}`);
    } finally {
      setBusy(false);
    }
  };

  const confirm = async () => {
    if (plan === null) return;
    setBusy(true);
    try {
      const done = await invoke<MatrixPlan>("bench_matrix_apply", { runId, cliId: plan.cliId });
      await Promise.all([profilesRes.reload("all"), settingsRes.reload("all")]);
      toast.success(t("bench.matrix.applied", { count: done.changes.length }));
      setPlan(null);
    } catch (e) {
      toast.error(`${t("bench.matrix.applyFailed")} : ${errMsg(e)}`);
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="dash-card bench-matrix" data-testid="bench-matrix">
      <h3 className="dash-title with-icon">
        <Grid3x3 size={16} aria-hidden="true" />
        {t("bench.matrix.title")}
      </h3>
      <p className="muted small">{t("bench.matrix.hint")}</p>
      {matrices.map((m) => (
        <div key={m.cliId} className="bench-matrix-cli">
          <div className="dash-card-head">
            <strong>{cliName(m.cliId)}</strong>
            <button
              type="button"
              className="btn btn--soft"
              disabled={disabled || busy}
              data-testid="bench-matrix-apply"
              onClick={() => void preview(m.cliId)}
            >
              <Check size={14} aria-hidden="true" /> {t("bench.matrix.apply")}
            </button>
          </div>
          <div className="bench-scroll">
            <table className="disk-table bench-table bench-matrix-table" data-testid="bench-matrix-table">
              <thead>
                <tr>
                  <th scope="col">{t("bench.matrix.class")}</th>
                  {m.columns.map((c) => (
                    <th key={c.variant} scope="col">
                      {c.model === "" ? (c.alias ?? c.variant) : c.model}
                      <span className="bench-model muted small">{t(`routing.tier.${c.tier}`)}</span>
                    </th>
                  ))}
                  <th scope="col">{t("bench.matrix.recommended")}</th>
                </tr>
              </thead>
              <tbody>
                {m.rows.map((r) => {
                  const rec = m.columns.find((c) => c.variant === r.recommended);
                  return (
                    <tr key={r.class} data-testid={`bench-matrix-row-${r.class}`}>
                      <th scope="row">{t(`bench.class.${r.class}`, { defaultValue: r.class })}</th>
                      {m.columns.map((c) => {
                        const cell = r.cells[c.variant];
                        if (cell === undefined) return <td key={c.variant}>—</td>;
                        const best = r.recommended === c.variant;
                        return (
                          <td key={c.variant} className={`mono${best ? " bench-rec" : ""}`}>
                            <span className={cell.successRate >= 1 ? "bench-good" : cell.successRate <= 0 ? "bench-bad" : ""}>
                              {t("bench.matrix.success", { ok: cell.successes, n: cell.n })}
                            </span>
                            <span className="bench-model muted small">
                              {cell.costMean === null ? "—" : formatUsd(cell.costMean, lng)} · {formatTokens(cell.tokensMean, lng)} ·{" "}
                              {secs(cell.durationMeanMs)}
                            </span>
                          </td>
                        );
                      })}
                      <td data-testid={`bench-matrix-rec-${r.class}`}>
                        {rec === undefined ? (
                          <span className="muted">{t("bench.matrix.none")}</span>
                        ) : (
                          <strong className="bench-rec-name">
                            <Star size={12} aria-hidden="true" /> {rec.alias ?? rec.model}
                          </strong>
                        )}
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
          {m.indicative && (
            <p className="muted small" data-testid="bench-matrix-indicative">
              {t("bench.matrix.indicative", { count: m.reps })}
            </p>
          )}
        </div>
      ))}
      <p className="muted small">{t("bench.matrix.rule")}</p>

      {plan !== null && (
        <div className="bench-matrix-plan" role="dialog" aria-label={t("bench.matrix.planTitle", { cli: cliName(plan.cliId) })} data-testid="bench-matrix-plan">
          <strong>{t("bench.matrix.planTitle", { cli: cliName(plan.cliId) })}</strong>
          {plan.changes.length === 0 ? (
            <p className="muted small">{t("bench.matrix.nothing")}</p>
          ) : (
            <ul className="bench-matrix-changes">
              {plan.changes.map((c) => (
                <li key={`${c.kind}-${c.target}`}>
                  <span>
                    {t(c.kind === "profile" ? "bench.matrix.profile" : "bench.matrix.routing", { name: target(c.kind, c.target) })}
                  </span>
                  <span className="mono">
                    {c.from ?? t("bench.matrix.unset")} → <strong>{c.to}</strong>
                  </span>
                </li>
              ))}
            </ul>
          )}
          {plan.skipped.length > 0 && (
            <p className="muted small">
              {plan.skipped.map((s) => `${target(s.target === "light" || s.target === "standard" ? "routing" : "profile", s.target)} : ${t(`bench.matrix.skip.${s.reason}`)}`).join(" · ")}
            </p>
          )}
          <p className="muted small">{t("bench.matrix.confirmHint")}</p>
          <div className="bench-actions">
            <button type="button" className="btn btn--primary" disabled={busy || plan.changes.length === 0} data-testid="bench-matrix-confirm" onClick={() => void confirm()}>
              {t("bench.matrix.confirm")}
            </button>
            <button type="button" className="btn btn--soft" disabled={busy} onClick={() => setPlan(null)}>
              {t("bench.cancel")}
            </button>
          </div>
        </div>
      )}
    </div>
  );
}

export default BenchMatrix;
