import { useEffect, useMemo, useState } from "react";
import InfoTip from "./InfoTip";
import { invoke } from "@tauri-apps/api/core";
import { ask } from "@tauri-apps/plugin-dialog";
import { useTranslation } from "react-i18next";
import { Clipboard, FlaskConical, Grid3x3, Loader2, Play, Square, Trash2 } from "lucide-react";
import BenchMatrix from "./BenchMatrix";
import CostShare from "./CostShare";
import { useShares } from "../hooks/share";
import { formatTokens, formatUsd } from "../format";
import {
  benchRunRes,
  benchTasksRes,
  resetProgress,
  useBenchProgress,
  type BenchEstimate,
  type BenchGroup,
  type BenchStats,
} from "../hooks/bench";
import { clisRes, launchable, settingsRes, updateSettings } from "../hooks/data";
import { errMsg } from "../hooks/resource";
import { useToast } from "../hooks/useToast";

const FAKE = "fake";
const MAX_REPS = 10;

function toggle<T>(list: readonly T[], v: T): T[] {
  return list.includes(v) ? list.filter((x) => x !== v) : [...list, v];
}

function Bench({ embedded = false }: { embedded?: boolean }) {
  const { t, i18n } = useTranslation();
  const toast = useToast();
  const lng = i18n.language;
  const en = lng.startsWith("en");
  const tasks = benchTasksRes.use("all");
  const clis = clisRes.use("all");
  const settings = settingsRes.use("all").data;
  const [workDir, setWorkDir] = useState<string | null>(null);
  const [runKey, setRunKey] = useState<string>("latest");
  const run = benchRunRes.use(runKey);
  const progress = useBenchProgress();

  const [taskSel, setTaskSel] = useState<string[] | null>(null);
  const [cliSel, setCliSel] = useState<string[] | null>(null);
  const [variants, setVariants] = useState<string[]>(["baseline", "routed"]);
  const [reps, setReps] = useState<number>(1);
  const [quotaCap, setQuotaCap] = useState<string>("");
  const [costCap, setCostCap] = useState<string>("");
  const [fetched, setEstimate] = useState<BenchEstimate | null>(null);
  const [starting, setStarting] = useState<boolean>(false);

  const list = tasks.data;
  const available = useMemo<string[]>(
    () => [...(clis.data ?? []).filter(launchable).map((c) => c.id), ...(list?.fake === true ? [FAKE] : [])],
    [clis.data, list?.fake],
  );
  // Par défaut : le dépôt réaliste (suite shop) ; les « mini » restent cochables.
  const taskIds = taskSel ?? list?.tasks.filter((x) => x.suite === "shop").map((x) => x.id) ?? [];
  const cliIds = (cliSel ?? available.filter((c) => c !== FAKE).slice(0, 1)).filter((c) => available.includes(c));
  const cliName = (id: string): string => (id === FAKE ? t("bench.fake") : (clis.data?.find((c) => c.id === id)?.name ?? id));
  const taskTitle = (id: string): string => {
    const task = list?.tasks.find((x) => x.id === id);
    return task === undefined ? id : en ? task.title.en : task.title.fr;
  };
  const variantLabel = (id: string): string =>
    id.startsWith("model-")
      ? t("bench.variant.fixed", { tier: t(`routing.tier.${id.slice(6)}`, { defaultValue: id }) })
      : t(`bench.variant.${id}`, { defaultValue: id });
  const fixedIds = (list?.variants ?? []).filter((v) => v.tier !== null).map((v) => v.id);
  const leverLabel = (id: string): string =>
    id === "concise"
      ? t("bench.lever.concise")
      : id === "projectMap"
        ? t("bench.lever.projectMap")
        : id === "maxTurns"
          ? t("bench.lever.maxTurns")
          : id === "routing"
            ? t("bench.lever.routing")
            : t(`bench.lever.${id}`, { defaultValue: id });

  const running = progress?.status === "running" || (run.data?.running ?? null) !== null;
  const ready = taskIds.length > 0 && cliIds.length > 0 && variants.length > 0 && reps >= 1 && reps <= MAX_REPS;
  const estimate = ready ? fetched : null;

  useEffect(() => {
    if (!ready) return;
    let alive = true;
    invoke<BenchEstimate>("bench_estimate", { clis: cliIds, variants, reps, taskIds })
      .then((e) => alive && setEstimate(e))
      .catch(() => alive && setEstimate(null));
    return () => {
      alive = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [ready, cliIds.join(","), variants.join(","), reps, taskIds.join(",")]);

  const start = async () => {
    if (estimate === null) return;
    setStarting(true);
    try {
      // Seule la CLI factice ne consomme rien : pas de confirmation pour elle.
      if (cliIds.some((c) => c !== FAKE)) {
        const ok = await ask(
          t("bench.confirm", { tokens: formatTokens(estimate.tokens, lng), cost: formatUsd(estimate.usd, lng), runs: estimate.runs }),
          { title: t("bench.confirmTitle"), kind: "warning", okLabel: t("bench.start"), cancelLabel: t("bench.cancel") },
        );
        if (!ok) return;
      }
      const capNum = (v: string): number | null => {
        const n = Number(v.replace(",", "."));
        return v.trim() !== "" && Number.isFinite(n) && n > 0 ? n : null;
      };
      const runId = await invoke<number>("bench_start", {
        clis: cliIds,
        variants,
        reps,
        taskIds,
        quotaCapPct: capNum(quotaCap),
        costCapUsd: capNum(costCap),
      });
      resetProgress(runId, estimate.runs);
      setRunKey("latest");
      await benchRunRes.reload("latest");
    } catch (e) {
      toast.error(`${t("bench.startFailed")} : ${errMsg(e)}`);
    } finally {
      setStarting(false);
    }
  };

  const cancel = () => {
    void invoke<void>("bench_cancel").catch((e: unknown) => toast.error(errMsg(e)));
  };

  const exportMd = async () => {
    try {
      const runId = run.data?.runId ?? null;
      const md = await invoke<string>("bench_export", { runId, lang: en ? "en" : "fr" });
      await navigator.clipboard.writeText(md);
      toast.success(t("bench.copied"));
    } catch (e) {
      toast.error(`${t("bench.exportFailed")} : ${errMsg(e)}`);
    }
  };

  const deleteRun = async () => {
    const runId = run.data?.runId ?? null;
    if (runId === null) return;
    try {
      const ok = await ask(t("bench.deleteConfirm", { date: new Date(runId).toLocaleString(lng) }), {
        title: t("bench.delete"),
        kind: "warning",
        okLabel: t("bench.delete"),
        cancelLabel: t("bench.cancel"),
      });
      if (!ok) return;
      await invoke<number>("bench_delete_run", { runId });
      setRunKey("latest");
      await benchRunRes.reload("latest");
      toast.success(t("bench.deleted"));
    } catch (e) {
      toast.error(`${t("bench.deleteFailed")} : ${errMsg(e)}`);
    }
  };

  const data = run.data;
  const summary = data?.aggregate.summary;
  const pct = (v: number | null | undefined): string => (v === null || v === undefined ? "—" : `${Math.round(v * 100)} %`);
  /** Variation signée : « −12 % », « +5 % » ; moins de tokens ou de coût = moins. */
  const variation = (v: number | null | undefined): string => {
    if (v === null || v === undefined) return "—";
    const r = Math.round(v);
    return r < 0 ? `−${Math.abs(r)} %` : r > 0 ? `+${r} %` : "0 %";
  };
  const varClass = (v: number | null | undefined): string =>
    v === null || v === undefined || Math.round(v) === 0 ? "" : v < 0 ? "bench-good" : "bench-bad";
  const secs = (ms: number | undefined): string => (ms === undefined ? "—" : `${new Intl.NumberFormat(lng, { maximumFractionDigits: 1, minimumFractionDigits: 1 }).format(ms / 1000)} s`);
  const tok = (s: BenchStats | undefined): string =>
    s === undefined ? "—" : s.n > 1 ? `${formatTokens(s.tokensMean, lng)} ± ${formatTokens(s.tokensStd, lng)}` : formatTokens(s.tokensMean, lng);
  const split = (s: BenchStats): string =>
    t("bench.split", {
      fresh: formatTokens(s.freshMean, lng),
      read: formatTokens(s.cacheReadMean, lng),
      write: formatTokens(s.cacheWriteMean, lng),
    });
  const hasCost = (data?.aggregate.groups ?? []).some((g) => Object.values(g.variants).some((s) => s?.costMean != null));
  const order = data?.aggregate.variantOrder ?? [];
  // Part du quota de chaque coût moyen (indicateur principal), quand elle est connue.
  const shares = useShares(
    (data?.aggregate.groups ?? []).flatMap((g) =>
      order.flatMap((v) => {
        const c = g.variants[v]?.costMean;
        return c != null && c > 0 ? [{ key: `${g.taskId}|${g.cliId}|${v}`, cliId: g.cliId, projectId: null, usd: c }] : [];
      }),
    ),
  );
  const others = order.filter((v) => v !== "baseline");
  const firstError = data?.rows.find((r) => r.error !== "" && r.error !== "cancelled")?.error;
  const stale = running && progress !== null && data?.runId !== progress.runId;
  const hasRows = (data?.rows.length ?? 0) > 0 && !stale;
  const cur = progress?.status === "running" ? progress.current : null;
  const share = progress === null || progress.total === 0 ? 0 : Math.round((progress.done / progress.total) * 100);

  return (
    <section className="dash bench" aria-label={t("bench.title")}>
      {!embedded && (
        <header className="dash-head">
          <h2 className="dash-title with-icon">
            <FlaskConical size={18} aria-hidden="true" />
            {t("bench.title")}
          </h2>
        </header>
      )}
      <p className="muted small bench-intro">{t("bench.intro")}</p>

      <div className="dash-body">
        <div className="dash-card bench-form">
          <fieldset className="bench-set" disabled={running}>
            <legend>{t("bench.tasks")}</legend>
            {list?.tasks.map((x) => (
              <label key={x.id} className="bench-check">
                <input type="checkbox" checked={taskIds.includes(x.id)} onChange={() => setTaskSel(toggle(taskIds, x.id))} />
                <span>{en ? x.title.en : x.title.fr}</span>
                {x.suite !== "shop" && <span className="tag">{t(`bench.suite.${x.suite}`, { defaultValue: x.suite })}</span>}
                <span className="tag">{t(`bench.class.${x.class}`, { defaultValue: x.class })}</span>
                <span className="muted small mono bench-est">~{formatTokens(x.estTokens, lng)}</span>
              </label>
            ))}
          </fieldset>
          <fieldset className="bench-set" disabled={running}>
            <legend>{t("bench.workDir")}</legend>
            <input
              type="text"
              className="mono"
              aria-label={t("bench.workDir")}
              placeholder={t("bench.workDirPlaceholder")}
              value={workDir ?? settings?.benchWorkDir ?? ""}
              onChange={(e) => setWorkDir(e.target.value)}
              onBlur={() => {
                if (workDir !== null && workDir !== (settings?.benchWorkDir ?? "")) {
                  void updateSettings({ benchWorkDir: workDir.trim() }).catch((e: unknown) => toast.error(errMsg(e)));
                }
              }}
            />
            <span className="muted small">{t("bench.workDirHint")}</span>
          </fieldset>
          <fieldset className="bench-set" disabled={running}>
            <legend>{t("bench.clis")}</legend>
            {available.length === 0 && <p className="muted small">{t("bench.noCli")}</p>}
            {available.map((c) => (
              <label key={c} className="bench-check">
                <input type="checkbox" checked={cliIds.includes(c)} onChange={() => setCliSel(toggle(cliIds, c))} />
                <span>{cliName(c)}</span>
              </label>
            ))}
          </fieldset>
          <fieldset className="bench-set" disabled={running}>
            <legend>
              {t("bench.variants")} <InfoTip>{t("infotip.settings")}</InfoTip>
            </legend>
            {list?.variants.map((v) => (
              <div key={v.id} className="bench-variant">
              <label className="bench-check">
                <input type="checkbox" checked={variants.includes(v.id)} onChange={() => setVariants(toggle(variants, v.id))} />
                <span>{variantLabel(v.id)}</span>
              </label>
              <p className="muted small bench-levers">
                {v.tier !== null ? t("bench.fixedHint") : v.levers.length === 0 ? t("bench.rawCli") : v.levers.map(leverLabel).join(" · ")}
              </p>
              </div>
            ))}
            {fixedIds.length > 0 && (
              <button type="button" className="btn btn--soft" data-testid="bench-matrix-preset" onClick={() => setVariants(fixedIds)}>
                <Grid3x3 size={14} aria-hidden="true" /> {t("bench.matrixPreset")}
              </button>
            )}
            <label className="bench-check bench-reps">
              <span>
                {t("bench.reps")} <InfoTip>{t("infotip.reps")}</InfoTip>
              </span>
              <input
                type="number"
                min={1}
                max={MAX_REPS}
                value={reps}
                aria-label={t("bench.reps")}
                onChange={(e) => setReps(Math.max(1, Math.min(MAX_REPS, Math.round(Number(e.target.value)) || 1)))}
              />
            </label>
            <label className="bench-check bench-reps">
              <span>
                {t("bench.quotaCap")} <InfoTip>{t("infotip.caps")}</InfoTip>
              </span>
              <input
                type="number"
                min={0}
                step={0.5}
                value={quotaCap}
                placeholder={t("bench.capNone")}
                aria-label={t("bench.quotaCap")}
                data-testid="bench-quota-cap"
                onChange={(e) => setQuotaCap(e.target.value)}
              />
            </label>
            <label className="bench-check bench-reps">
              <span>{t("bench.costCap")}</span>
              <input
                type="number"
                min={0}
                step={0.5}
                value={costCap}
                placeholder={t("bench.capNone")}
                aria-label={t("bench.costCap")}
                data-testid="bench-cost-cap"
                onChange={(e) => setCostCap(e.target.value)}
              />
            </label>
          </fieldset>
        </div>

        <div className="dash-card bench-launch">
          <p className="bench-estimate" data-testid="bench-estimate">
            {estimate === null
              ? t("bench.estimateNone")
              : t("bench.estimate", {
                  runs: estimate.runs,
                  tokens: formatTokens(estimate.tokens, lng),
                  cost: formatUsd(estimate.usd, lng),
                })}
            {estimate !== null && variants.length > 1 && (
              <span className="muted small bench-per-variant" data-testid="bench-estimate-variants">
                {" "}
                {t("bench.estimateByVariant", {
                  list: variants.map((v) => `${variantLabel(v)} ${formatUsd(estimate.perVariant[v] ?? 0, lng)}`).join(" · "),
                })}
              </span>
            )}
          </p>
          {running ? (
            <button type="button" className="btn btn--soft" onClick={cancel}>
              <Square size={14} aria-hidden="true" /> {t("bench.stop")}
            </button>
          ) : (
            <button type="button" className="btn btn--primary" disabled={!ready || estimate === null || starting} onClick={() => void start()}>
              {starting ? <Loader2 size={14} className="spin" aria-hidden="true" /> : <Play size={14} aria-hidden="true" />} {t("bench.start")}
            </button>
          )}
        </div>

        {progress !== null && (running || progress.status !== "running") && (
          <div className="dash-card bench-progress" data-testid="bench-progress" role="status">
            <div className="bench-progress-top">
              <strong>
                {progress.status === "cancelled"
                  ? t("bench.statusCancelled", { done: progress.done, total: progress.total })
                  : progress.status === "capped"
                    ? t("bench.statusCapped", { done: progress.done, total: progress.total })
                    : progress.status === "done"
                    ? t("bench.statusDone", { total: progress.total })
                    : progress.status === "error"
                      ? `${t("bench.statusError")} : ${progress.error ?? ""}`
                      : t("bench.progress", { done: progress.done, total: progress.total })}
              </strong>
              {cur !== null && (
                <span className="muted small mono">
                  {taskTitle(cur.taskId)} · {cliName(cur.cliId)} · {variantLabel(cur.variant)} · #{cur.rep}
                </span>
              )}
            </div>
            {progress.warning !== undefined && progress.warning !== null && (
              <p className="muted small" data-testid="bench-warning">
                {progress.warning}
              </p>
            )}
            <div className="bench-bar" aria-hidden="true">
              <span style={{ width: `${share}%` }} />
            </div>
          </div>
        )}

        {data !== undefined && data.runs.length > 1 && (
          <label className="bench-runs small">
            <span className="muted">{t("bench.run")}</span>
            <select value={String(data.runId ?? "")} onChange={(e) => setRunKey(e.target.value)} aria-label={t("bench.run")}>
              {data.runs.map((id) => (
                <option key={id} value={String(id)}>
                  {new Date(id).toLocaleString(lng)}
                </option>
              ))}
            </select>
          </label>
        )}

        {hasRows && data !== undefined && data.matrices.length > 0 && (
          <BenchMatrix matrices={data.matrices} runId={data.runId} cliName={cliName} disabled={running} />
        )}

        {hasRows && data !== undefined && summary !== undefined ? (
          <div className="dash-card bench-results">
            <div className="dash-card-head">
              <div data-testid="bench-summary" className="bench-summary">
                {others.length === 0 || others.every((v) => summary.byVariant[v]?.variationPct == null) ? (
                  <strong>{running ? t("bench.partial") : t("bench.summaryNone")}</strong>
                ) : (
                  others.map((v) => {
                    const vs = summary.byVariant[v];
                    if (vs === undefined || vs.variationPct === null) return null;
                    const money = (n: number | null): string => (n === null ? "—" : formatUsd(n, lng));
                    return (
                      <p key={v} className="bench-summary-line">
                        <strong>
                          {t("bench.summaryLine", {
                            variant: variantLabel(v),
                            tokens: variation(vs.variationPct),
                            cost:
                              vs.costVariationPct === null
                                ? ""
                                : t("bench.summaryCost", { cost: variation(vs.costVariationPct), from: money(vs.baselineCost), to: money(vs.cost) }),
                            from: pct(summary.successBaseline),
                            to: pct(vs.successRate),
                          })}
                        </strong>
                      </p>
                    );
                  })
                )}
              </div>
              <div className="bench-actions">
                <button type="button" className="btn btn--soft" onClick={() => void exportMd()}>
                  <Clipboard size={14} aria-hidden="true" /> {t("bench.export")}
                </button>
                <button type="button" className="btn btn--soft" disabled={running} onClick={() => void deleteRun()}>
                  <Trash2 size={14} aria-hidden="true" /> {t("bench.delete")}
                </button>
              </div>
            </div>
            <div className="bench-scroll">
            <table className="disk-table bench-table" data-testid="bench-table">
              <thead>
                <tr>
                  <th scope="col">{t("bench.col.task")}</th>
                  <th scope="col">{t("bench.col.cli")}</th>
                  {hasCost &&
                    order.map((v) => (
                      <th key={`c-${v}`} scope="col">
                        {t("bench.col.cost", { variant: variantLabel(v) })}
                      </th>
                    ))}
                  {order.map((v) => (
                    <th key={v} scope="col" title={t("bench.splitHint")}>
                      {t("bench.col.tokens", { variant: variantLabel(v) })}
                    </th>
                  ))}
                  {hasCost && <th scope="col">{t("bench.col.costVariation")}</th>}
                  <th scope="col" title={t("bench.variationHint")}>
                    {t("bench.col.variation")}
                  </th>
                  <th scope="col">{t("bench.col.duration")}</th>
                  <th scope="col">{t("bench.col.success")}</th>
                </tr>
              </thead>
              <tbody>
                {data.aggregate.groups.map((g: BenchGroup) => {
                  return (
                    <tr key={`${g.taskId}-${g.cliId}`}>
                      <th scope="row">{taskTitle(g.taskId)}</th>
                      <td>{cliName(g.cliId)}</td>
                      {hasCost &&
                        order.map((v) => {
                          const cm = g.variants[v]?.costMean ?? null;
                          return (
                            <td key={`c-${v}`} className="mono" data-testid="bench-cost-cell">
                              {cm === null ? "—" : <CostShare usd={cm} share={shares.get(`${g.taskId}|${g.cliId}|${v}`)} />}
                            </td>
                          );
                        })}
                      {order.map((v) => {
                        const st = g.variants[v];
                        return (
                          <td key={v} className="mono">
                            <span className="bench-tok-sec">{tok(st)}</span>
                            {st !== undefined && (
                              <span className="bench-split muted small" data-testid="bench-split" title={t("bench.splitHint")}>
                                {split(st)}
                              </span>
                            )}
                            {st !== undefined && st.models.length > 0 && (
                              <span className="bench-model muted small" title={t("bench.model")}>
                                {st.models.join(", ")}
                              </span>
                            )}
                          </td>
                        );
                      })}
                      {hasCost && (
                        <td className="mono">
                          {others.length === 0
                            ? "—"
                            : others.map((v) => (
                                <span key={v} className={`bench-var ${varClass(g.costVariations[v])}`}>
                                  {others.length > 1 && `${variantLabel(v)} `}
                                  {variation(g.costVariations[v])}
                                </span>
                              ))}
                        </td>
                      )}
                      <td className="mono">
                        {others.length === 0
                          ? "—"
                          : others.map((v) => (
                              <span key={v} className={`bench-var ${varClass(g.variations[v])}`}>
                                {others.length > 1 && `${variantLabel(v)} `}
                                {variation(g.variations[v])}
                              </span>
                            ))}
                      </td>
                      <td className="mono">{order.map((v) => secs(g.variants[v]?.durationMeanMs)).join(" → ")}</td>
                      <td className="mono">{order.map((v) => pct(g.variants[v]?.successRate)).join(" → ")}</td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
            </div>
            {firstError !== undefined && <p className="alert alert--inline small">{`${t("bench.someErrors")} : ${firstError}`}</p>}
            <p className="muted small">{t("bench.footnote", { count: summary.runs })}</p>
          </div>
        ) : (
          !running && <p className="muted small">{t("bench.noResults")}</p>
        )}
      </div>
    </section>
  );
}

export default Bench;
