import { useDraft } from "../hooks/useDraft";
import { useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { ask } from "@tauri-apps/plugin-dialog";
import { useTranslation } from "react-i18next";
import {
  Check,
  ChevronDown,
  ChevronRight,
  CircleDashed,
  Clock,
  FlaskConical,
  GitMerge,
  Loader2,
  Swords,
  Terminal,
  Trophy,
  X,
} from "lucide-react";
import { agentsRes, clisRes, launchable, sessionsRes } from "../hooks/data";
import { stationRes } from "../hooks/station";
import { errMsg } from "../hooks/resource";
import { useToast } from "../hooks/useToast";
import { SECRETS_BLOCK_PREFIX } from "../hooks/secrets";
import { useIntent } from "../hooks/intents";
import {
  bestofCompareRes,
  bestofGroupsRes,
  bestofPick,
  bestofStart,
  type BestOfTier,
  type Candidate,
  type TestResult,
} from "../hooks/bestof";
import { formatDuration, formatTokens } from "../format";
import { useShares } from "../hooks/share";
import CostShare from "./CostShare";

interface Props {
  projectId: number;
}

const TIERS: readonly BestOfTier[] = ["light", "standard", "heavy"];

function StateCell({ c }: { c: Candidate }) {
  const { t } = useTranslation();
  const label = t(`bestof.state.${c.state}`);
  return (
    <span className={`bestof-state bestof-state--${c.state}`}>
      {c.state === "running" && <Loader2 size={12} className="spin" aria-hidden="true" />}
      {c.state === "done" && <Check size={12} aria-hidden="true" />}
      {c.state === "failed" && <X size={12} aria-hidden="true" />}
      {(c.state === "idle" || c.state === "nochange") && <CircleDashed size={12} aria-hidden="true" />}
      {label}
    </span>
  );
}

function TestsCell({ tests, enabled }: { tests: TestResult | null; enabled: boolean }) {
  const { t } = useTranslation();
  if (!enabled) return <span className="muted">—</span>;
  if (tests === null) return <span className="muted">{t("bestof.tests.waiting")}</span>;
  const hint = tests.output === "" ? undefined : tests.output;
  return (
    <span className={`bestof-test bestof-test--${tests.status}`} title={hint}>
      {tests.status === "running" && <Loader2 size={12} className="spin" aria-hidden="true" />}
      {tests.status === "pass" && <Check size={12} aria-hidden="true" />}
      {tests.status === "fail" && <X size={12} aria-hidden="true" />}
      {tests.status === "timeout" && <Clock size={12} aria-hidden="true" />}
      {t(`bestof.tests.${tests.status}`)}
    </span>
  );
}

function BestOfPanel({ projectId }: Props) {
  const { t, i18n } = useTranslation();
  const lng = i18n.language;
  const toast = useToast();
  const [open, setOpen] = useState<boolean>(true);
  const [creating, setCreating] = useState<boolean>(false);
  const [busy, setBusy] = useState<boolean>(false);
  const [pickingId, setPickingId] = useState<number | null>(null);
  const [task, setTask, clearTask] = useDraft(`bestof:${projectId}`);
  const [chosen, setChosen] = useState<string[]>([]);
  const [tier, setTier] = useState<BestOfTier | "">("");
  const [testCommand, setTestCommand] = useState<string>("");
  const [selected, setSelected] = useState<number | null>(null);

  const groupsState = bestofGroupsRes.use(projectId);
  const groups = groupsState.data ?? [];
  const groupId = groups.find((g) => g.id === selected)?.id ?? groups[0]?.id ?? null;
  const cmpState = bestofCompareRes.use(groupId);
  const cmp = cmpState.data;
  const shares = useShares(
    (cmp?.candidates ?? []).flatMap((c) =>
      c.costUsd !== null && !c.costPartial ? [{ key: String(c.agentId), cliId: c.cliId, projectId, usd: c.costUsd }] : [],
    ),
  );
  const clis = (clisRes.use("all").data ?? []).filter(launchable);
  const station = stationRes.use(projectId).data;
  // Même règle que le backend : seuls les agents en cours comptent.
  const present = (agentsRes.use(projectId).data ?? []).filter((a) => a.sessionState === "running").length;
  const cliName = (id: string | null): string =>
    id === null ? t("agents.shell") : (clis.find((c) => c.id === id)?.name ?? id);

  const picked = cmp?.group.pickedAgentId ?? null;
  const live = groupId !== null && picked === null;

  // Rafraîchit la comparaison : à l'événement Rust (tests finis, choix fait) et
  // régulièrement tant que le groupe n'est pas tranché (états des sessions, diff).
  useEffect(() => {
    if (groupId === null) return undefined;
    const timer = live ? window.setInterval(() => void bestofCompareRes.reload(groupId), 4000) : undefined;
    const off = listen("bestof-changed", () => {
      void bestofCompareRes.reload(groupId);
      void bestofGroupsRes.reload(projectId);
    });
    return () => {
      if (timer !== undefined) window.clearInterval(timer);
      void off.then((f) => f());
    };
  }, [groupId, live, projectId]);

  const toggleCli = (id: string) =>
    setChosen((cur) => (cur.includes(id) ? cur.filter((c) => c !== id) : [...cur, id]));

  const startForm = () => {
    if (creating) {
      setCreating(false);
      return;
    }
    setOpen(true);
    setCreating(true);
    setChosen(clis.slice(0, 2).map((c) => c.id));
  };

  useIntent("bestOf", projectId, () => {
    if (!creating) startForm();
  });

  const max = station?.maxAgents ?? null;
  const tooMany = max !== null && present + chosen.length > max;
  const canStart = !busy && task.trim() !== "" && chosen.length >= 2 && !tooMany;

  const start = async () => {
    if (!canStart) return;
    setBusy(true);
    try {
      const g = await bestofStart({
        projectId,
        task,
        clis: chosen,
        tier: tier === "" ? null : tier,
        testCommand: testCommand.trim() === "" ? null : testCommand,
      });
      clearTask();
      setCreating(false);
      setSelected(g.id);
      await Promise.all([
        bestofGroupsRes.reload(projectId),
        agentsRes.reload(projectId),
        sessionsRes.reload("all"),
      ]);
      void bestofCompareRes.reload(g.id);
      toast.success(t("bestof.started", { count: chosen.length }));
    } catch (e) {
      toast.error(`${t("bestof.startFailed")} : ${errMsg(e)}`);
    } finally {
      setBusy(false);
    }
  };

  const pick = async (c: Candidate) => {
    if (groupId === null || cmp === undefined) return;
    const others = cmp.candidates.length - 1;
    const ok = await ask(t("bestof.confirmPick", { name: cliName(c.cliId), branch: c.branch, count: others }), {
      kind: "warning",
    });
    if (!ok) return;
    setPickingId(c.agentId);
    try {
      let out;
      try {
        out = await bestofPick(groupId, c.agentId);
      } catch (e) {
        const msg = errMsg(e);
        if (!msg.startsWith(SECRETS_BLOCK_PREFIX)) throw e;
        // Secrets détectés dans le diff : fusion seulement après confirmation explicite.
        const list = msg.split("\n").slice(1).join("\n");
        const go = await ask(t("bestof.secretsConfirm", { list }), { kind: "warning" });
        if (!go) return;
        out = await bestofPick(groupId, c.agentId, true);
      }
      toast.success(t("bestof.picked", { branch: out.mergedBranch, base: out.baseBranch, count: out.removed.length }));
      if (out.failures.length > 0) toast.error(`${t("bestof.cleanupFailed")} : ${out.failures.join(" ; ")}`);
    } catch (e) {
      toast.error(`${t("bestof.pickFailed")} : ${errMsg(e)}`);
    } finally {
      setPickingId(null);
      await Promise.all([
        bestofGroupsRes.reload(projectId),
        bestofCompareRes.reload(groupId),
        agentsRes.reload(projectId),
        sessionsRes.reload("all"),
      ]);
    }
  };

  const hasTests = cmp?.group.testCommand != null;

  return (
    <section className="usage bestof" aria-label={t("bestof.title")} data-testid="bestof-panel">
      <div className="usage-head">
        <button
          type="button"
          className="usage-toggle"
          aria-expanded={open}
          aria-controls="bestof-body"
          title={t("bestof.toggle")}
          onClick={() => setOpen((o) => !o)}
        >
          {open ? <ChevronDown size={14} aria-hidden="true" /> : <ChevronRight size={14} aria-hidden="true" />}
          <Swords size={16} aria-hidden="true" />
          <h2 className="usage-title">{t("bestof.title")}</h2>
        </button>
        <button
          type="button"
          className="btn btn--soft btn--sm"
          aria-expanded={creating}
          data-testid="bestof-open"
          onClick={startForm}
        >
          <Trophy size={14} aria-hidden="true" /> {t("bestof.new")}
        </button>
      </div>
      {open && (
        <div id="bestof-body" className="usage-body">
          <p className="muted small">{t("bestof.hint")}</p>
          {creating && (
            <form
              className="agent-form bestof-form"
              data-testid="bestof-form"
              onSubmit={(e) => {
                e.preventDefault();
                void start();
              }}
            >
              <label className="field">
                <span>{t("bestof.task")}</span>
                <textarea
                  autoFocus
                  rows={3}
                  value={task}
                  disabled={busy}
                  placeholder={t("bestof.taskPlaceholder")}
                  data-testid="bestof-task"
                  onChange={(e) => setTask(e.target.value)}
                />
              </label>
              <fieldset className="bestof-clis">
                <legend>{t("bestof.clis")}</legend>
                {clis.length === 0 && <p className="muted small">{t("bestof.noClis")}</p>}
                {clis.map((c) => (
                  <label key={c.id} className="bestof-cli">
                    <input
                      type="checkbox"
                      checked={chosen.includes(c.id)}
                      disabled={busy}
                      data-testid={`bestof-cli-${c.id}`}
                      onChange={() => toggleCli(c.id)}
                    />
                    {c.name}
                  </label>
                ))}
              </fieldset>
              <div className="bestof-row">
                <label className="field">
                  <span>{t("bestof.tier")}</span>
                  <select value={tier} disabled={busy} onChange={(e) => setTier(e.target.value as BestOfTier | "")}>
                    <option value="">{t("bestof.tierAuto")}</option>
                    {TIERS.map((x) => (
                      <option key={x} value={x}>
                        {t(`routing.tier.${x}`)}
                      </option>
                    ))}
                  </select>
                </label>
                <label className="field bestof-test-field">
                  <span>{t("bestof.testCommand")}</span>
                  <input
                    value={testCommand}
                    disabled={busy}
                    className="mono"
                    placeholder={t("bestof.testPlaceholder")}
                    data-testid="bestof-test-command"
                    onChange={(e) => setTestCommand(e.target.value)}
                  />
                </label>
              </div>
              <p className={`small ${tooMany ? "alert" : "muted"}`} role={tooMany ? "alert" : undefined} data-testid="bestof-estimate">
                {tooMany
                  ? t("bestof.tooMany", { count: chosen.length, present, max })
                  : t("bestof.estimate", { count: chosen.length })}
              </p>
              <div className="row-actions">
                <button type="button" className="btn btn--ghost" disabled={busy} onClick={() => setCreating(false)}>
                  {t("agents.cancel")}
                </button>
                <button type="submit" className="btn btn--primary" disabled={!canStart} aria-busy={busy} data-testid="bestof-start">
                  {busy ? <Loader2 size={14} className="spin" aria-hidden="true" /> : <Swords size={14} aria-hidden="true" />}
                  {busy ? t("bestof.starting") : t("bestof.start")}
                </button>
              </div>
            </form>
          )}
          {groupsState.data === undefined && groupsState.error !== "" && (
            <p role="alert" className="alert">{`${t("bestof.loadFailed")} : ${groupsState.error}`}</p>
          )}
          {groupsState.data !== undefined && groups.length === 0 && !creating && (
            <p className="muted small">{t("bestof.empty")}</p>
          )}
          {groups.length > 0 && (
            <div className="bestof-groups">
              <label className="field field--inline">
                <span>{t("bestof.group")}</span>
                <select
                  value={groupId ?? ""}
                  data-testid="bestof-group"
                  onChange={(e) => setSelected(Number(e.target.value))}
                >
                  {groups.map((g) => (
                    <option key={g.id} value={g.id}>
                      {`${g.task.length > 48 ? `${g.task.slice(0, 48)}…` : g.task} · ${t("bestof.candidates", { count: g.candidates })}`}
                    </option>
                  ))}
                </select>
              </label>
            </div>
          )}
          {cmp !== undefined && (
            <>
              <p className="bestof-task small" title={cmp.group.task}>
                <strong>{t("bestof.task")}</strong> {cmp.group.task}
              </p>
              {hasTests && (
                <p className="small muted">
                  <FlaskConical size={12} aria-hidden="true" /> {t("bestof.testWith")} <code className="mono">{cmp.group.testCommand}</code>
                </p>
              )}
              {picked !== null && (
                <p className="small bestof-done" data-testid="bestof-picked">
                  <GitMerge size={13} aria-hidden="true" /> {t("bestof.alreadyPicked")}
                </p>
              )}
              <div className="cli-table-wrap">
                <table className="usage-table bestof-table" data-testid="bestof-table">
                  <thead>
                    <tr>
                      <th scope="col">{t("bestof.cols.cli")}</th>
                      <th scope="col">{t("bestof.cols.state")}</th>
                      <th scope="col" className="num">{t("bestof.cols.duration")}</th>
                      <th scope="col" className="num">{t("bestof.cols.files")}</th>
                      <th scope="col" className="num">{t("bestof.cols.lines")}</th>
                      <th scope="col" className="num">{t("bestof.cols.tokens")}</th>
                      <th scope="col" className="num">{t("bestof.cols.cost")}</th>
                      <th scope="col">{t("bestof.cols.tests")}</th>
                      <th scope="col">
                        <span className="sr-only">{t("bestof.cols.action")}</span>
                      </th>
                    </tr>
                  </thead>
                  <tbody>
                    {cmp.candidates.map((c) => {
                      const best = cmp.bestAgentId === c.agentId;
                      return (
                        <tr
                          key={c.agentId}
                          className={best ? "bestof-row--best" : c.picked ? "bestof-row--picked" : undefined}
                          data-testid={`bestof-row-${c.agentId}`}
                          data-best={best}
                        >
                          <th scope="row" className="cli-name">
                            <div className="bestof-cli-cell">
                            <span className="bestof-cli-name">{cliName(c.cliId)}</span>
                            {best && (
                              <span className="tag bestof-best" title={t("bestof.bestHint")}>
                                <Trophy size={11} aria-hidden="true" /> {t("bestof.best")}
                              </span>
                            )}
                            {c.picked && <span className="tag tag--muted">{t("bestof.kept")}</span>}
                            <span className="small muted mono bestof-model">
                              {c.model === null ? "—" : c.modelPlanned ? `${c.model} · ${t("conflicts.modelPlanned")}` : c.model}
                            </span>
                            </div>
                          </th>
                          <td>
                            <StateCell c={c} />
                          </td>
                          <td className="num mono">{c.durationSecs === null ? "—" : formatDuration(c.durationSecs * 1000)}</td>
                          <td className="num mono">{c.filesChanged}</td>
                          <td className="num mono">
                            <span className="add">+{c.insertions}</span> <span className="del">−{c.deletions}</span>
                          </td>
                          <td className="num mono">{c.tokens === null ? "—" : formatTokens(c.tokens, lng)}</td>
                          <td className="num mono">
                            {c.costUsd === null ? (
                              "—"
                            ) : c.costPartial ? (
                              t("usage.costUnknown")
                            ) : (
                              <CostShare usd={c.costUsd} share={shares.get(String(c.agentId))} />
                            )}
                          </td>
                          <td>
                            <TestsCell tests={c.tests} enabled={hasTests} />
                          </td>
                          <td className="num">
                            {picked === null && (
                              <button
                                type="button"
                                className={`btn btn--sm ${best ? "btn--primary" : "btn--soft"}`}
                                disabled={pickingId !== null || c.state === "running" || c.state === "nochange"}
                                aria-busy={pickingId === c.agentId}
                                data-testid={`bestof-pick-${c.agentId}`}
                                title={c.state === "running" ? t("bestof.pickRunning") : c.state === "nochange" ? t("bestof.state.nochange") : undefined}
                                onClick={() => void pick(c)}
                              >
                                {pickingId === c.agentId ? (
                                  <Loader2 size={13} className="spin" aria-hidden="true" />
                                ) : (
                                  <GitMerge size={13} aria-hidden="true" />
                                )}
                                {t("bestof.keep")}
                              </button>
                            )}
                          </td>
                        </tr>
                      );
                    })}
                  </tbody>
                </table>
              </div>
              {picked === null && cmp.bestAgentId === null && cmp.candidates.some((c) => c.state === "running") && (
                <p className="small muted">
                  <Terminal size={12} aria-hidden="true" /> {t("bestof.waiting")}
                </p>
              )}
            </>
          )}
        </div>
      )}
    </section>
  );
}

export default BestOfPanel;
