import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { ask } from "@tauri-apps/plugin-dialog";
import { useTranslation } from "react-i18next";
import { ChevronDown, ChevronRight, Moon, MoonStar, X } from "lucide-react";
import { clisRes } from "../hooks/data";
import { useIntent } from "../hooks/intents";
import { nightRes, timeToMin, type NightInfo, type NightPlanInput } from "../hooks/night";
import { errMsg } from "../hooks/resource";
import { taskGraphRes } from "../hooks/taskgraph";
import { useToast } from "../hooks/useToast";
import { formatUsd } from "../format";
import "../night.css";

interface Props {
  projectId: number;
}

/** Heure locale « HH:MM » d'un instant en ms ; avec le jour si ce n'est pas aujourd'hui. */
export function clockLabel(ms: number, lng: string): string {
  const d = new Date(ms);
  const time = d.toLocaleTimeString(lng, { hour: "2-digit", minute: "2-digit" });
  return d.toDateString() === new Date().toDateString()
    ? time
    : `${d.toLocaleDateString(lng, { weekday: "short" })} ${time}`;
}

/** Mode nuit : file de tâches lancée au reset de quota, budget et heure de fin, rapport au réveil. */
function NightPanel({ projectId }: Props) {
  const { t, i18n } = useTranslation();
  const lng = i18n.language;
  const toast = useToast();
  const res = nightRes.use(projectId);
  const info: NightInfo | undefined = res.data;
  const plan = info?.plan ?? null;
  const graph = taskGraphRes.use(projectId);
  const clis = clisRes.use("all");
  const candidates = (graph.data?.tasks ?? []).filter((x) => x.status === "todo" || x.status === "blocked");
  const cliList = (clis.data ?? []).filter((c) => c.enabled);

  const [open, setOpen] = useState<boolean | null>(null);
  const isOpen = open ?? plan !== null;
  const [picked, setPicked] = useState<number[]>([]);
  const [cli, setCli] = useState<string>("");
  const [usd, setUsd] = useState<string>("5");
  const [tokens, setTokens] = useState<string>("");
  const [endTime, setEndTime] = useState<string>("07:00");
  const [fixedTime, setFixedTime] = useState<string>("03:00");
  const [busy, setBusy] = useState<boolean>(false);

  const cliId = cli !== "" ? cli : (cliList[0]?.id ?? "claude");
  const reset = info?.resets[cliId];

  useEffect(() => {
    const un = [
      listen<number>("night-changed", (e) => {
        if (e.payload === projectId) void nightRes.reload(projectId);
      }),
      listen<number>("taskgraph-changed", (e) => {
        if (e.payload === projectId) void nightRes.reload(projectId);
      }),
    ];
    return () => {
      un.forEach((p) => void p.then((fn) => fn()));
    };
  }, [projectId]);

  useIntent("night", projectId, () => {
    setOpen(true);
    document.getElementById("night-panel")?.scrollIntoView({ block: "center" });
  });

  const toggleTask = (id: number) => setPicked((cur) => (cur.includes(id) ? cur.filter((x) => x !== id) : [...cur, id]));

  const schedule = async () => {
    const budgetUsd = usd.trim() === "" ? null : Number(usd.replace(",", "."));
    const budgetTokens = tokens.trim() === "" ? null : Math.round(Number(tokens));
    const endMin = timeToMin(endTime);
    const fixedMin = timeToMin(fixedTime);
    const ids = picked.filter((id) => candidates.some((c) => c.id === id));
    if (ids.length === 0) return toast.error(t("night.needTasks"));
    if ((budgetUsd === null || Number.isNaN(budgetUsd)) && (budgetTokens === null || Number.isNaN(budgetTokens))) {
      return toast.error(t("night.needBudget"));
    }
    if (endMin === null || (reset === undefined && fixedMin === null)) return toast.error(t("night.needTime"));
    const input: NightPlanInput = {
      cli: cliId,
      budgetUsd: budgetUsd !== null && !Number.isNaN(budgetUsd) ? budgetUsd : null,
      budgetTokens: budgetTokens !== null && !Number.isNaN(budgetTokens) ? budgetTokens : null,
      endMin,
      fixedMin,
      taskIds: ids,
    };
    setBusy(true);
    try {
      await invoke<void>("night_schedule", { projectId, input });
      await nightRes.reload(projectId);
      await taskGraphRes.reload(projectId);
      setPicked([]);
      toast.success(t("night.scheduledToast"));
    } catch (e) {
      toast.error(`${t("night.scheduleFailed")} : ${errMsg(e)}`);
    } finally {
      setBusy(false);
    }
  };

  const cancel = async () => {
    if (plan?.state === "running" && !(await ask(t("night.confirmCancel"), { kind: "warning" }))) return;
    setBusy(true);
    try {
      await invoke<void>("night_cancel", { projectId });
      await nightRes.reload(projectId);
      await taskGraphRes.reload(projectId);
      toast.info(t("night.cancelledToast"));
    } catch (e) {
      toast.error(`${t("night.cancelFailed")} : ${errMsg(e)}`);
    } finally {
      setBusy(false);
    }
  };

  const budgetText = (p: NonNullable<NightInfo["plan"]>) =>
    [p.budgetUsd !== null ? formatUsd(p.budgetUsd, lng) : null, p.budgetTokens !== null ? `${p.budgetTokens} tokens` : null]
      .filter((x): x is string => x !== null)
      .join(" · ");

  return (
    <section className="usage rules night" id="night-panel" aria-label={t("night.title")} data-testid="night-panel">
      <div className="usage-head">
        <button
          type="button"
          className="usage-toggle"
          aria-expanded={isOpen}
          aria-controls="night-body"
          title={t("night.toggle")}
          onClick={() => setOpen(!isOpen)}
        >
          {isOpen ? <ChevronDown size={14} aria-hidden="true" /> : <ChevronRight size={14} aria-hidden="true" />}
          <Moon size={16} aria-hidden="true" />
          <h2 className="usage-title">{t("night.title")}</h2>
          {plan !== null && (
            <span className="night-badge mono small" data-testid="night-badge" data-state={plan.state}>
              <MoonStar size={12} aria-hidden="true" />
              {plan.state === "running" ? t("night.badgeRunning") : t("night.badge", { time: clockLabel(plan.triggerAt, lng) })}
            </span>
          )}
        </button>
      </div>
      {isOpen && (
        <div id="night-body" className="usage-body">
          <p className="muted small">{t("night.intro")}</p>
          {plan !== null ? (
            <div className="night-plan" data-testid="night-plan">
              <p data-testid="night-plan-line">
                <strong>
                  {plan.state === "running"
                    ? t("night.runningSince", { time: clockLabel(plan.startedAt ?? plan.triggerAt, lng), end: clockLabel(plan.endAt, lng) })
                    : t("night.scheduled", { time: clockLabel(plan.triggerAt, lng) })}
                </strong>
              </p>
              <p className="muted small mono">
                {plan.cli} · {t(`night.source.${plan.triggerSource}`)} · {t("night.ends", { time: clockLabel(plan.endAt, lng) })} ·{" "}
                {t("night.budgetLine", { value: budgetText(plan) })} · {t("night.tasksCount", { count: plan.taskIds.length })}
              </p>
              <p className="muted small">{t("night.awake")}</p>
              <button type="button" className="btn btn--soft" disabled={busy} data-testid="night-cancel" onClick={() => void cancel()}>
                <X size={14} aria-hidden="true" />
                {t("night.cancel")}
              </button>
            </div>
          ) : candidates.length === 0 ? (
            <p className="muted small" data-testid="night-empty">
              {t("night.noTasks")}
            </p>
          ) : (
            <div className="night-form">
              <fieldset className="night-tasks">
                <legend className="usage-h">{t("night.pickTasks")}</legend>
                {candidates.map((c) => (
                  <label key={c.id} className="bench-check night-task" data-testid="night-task">
                    <input type="checkbox" checked={picked.includes(c.id)} onChange={() => toggleTask(c.id)} />
                    <span className="mono small muted">{c.extId}</span>
                    <span>{c.title}</span>
                    <span className="muted small">{t(`night.status.${c.status as "todo" | "blocked"}`)}</span>
                  </label>
                ))}
              </fieldset>
              <div className="night-fields">
                <label className="field field--narrow">
                  <span>{t("night.cli")}</span>
                  <select value={cliId} data-testid="night-cli" onChange={(e) => setCli(e.target.value)}>
                    {(cliList.length > 0 ? cliList.map((c) => ({ id: c.id, name: c.name })) : [{ id: "claude", name: "claude" }]).map((c) => (
                      <option key={c.id} value={c.id}>
                        {c.name}
                      </option>
                    ))}
                  </select>
                </label>
                <label className="field field--narrow">
                  <span>{t("night.budgetUsd")}</span>
                  <input type="text" inputMode="decimal" value={usd} data-testid="night-usd" onChange={(e) => setUsd(e.target.value)} />
                </label>
                <label className="field field--narrow">
                  <span>{t("night.budgetTokens")}</span>
                  <input type="text" inputMode="numeric" value={tokens} data-testid="night-tokens" onChange={(e) => setTokens(e.target.value)} />
                </label>
                <label className="field field--narrow">
                  <span>{t("night.endTime")}</span>
                  <input type="time" value={endTime} data-testid="night-end" onChange={(e) => setEndTime(e.target.value)} />
                </label>
                <label className="field field--narrow">
                  <span>{t("night.fixedTime")}</span>
                  <input type="time" value={fixedTime} data-testid="night-fixed" onChange={(e) => setFixedTime(e.target.value)} />
                </label>
              </div>
              <p className="muted small" data-testid="night-reset">
                {reset !== undefined ? t("night.resetKnown", { time: clockLabel(reset, lng) }) : t("night.resetUnknown")}
              </p>
              <div className="rules-bar">
                <button type="button" className="btn btn--primary" disabled={busy} data-testid="night-schedule" onClick={() => void schedule()}>
                  <Moon size={14} aria-hidden="true" />
                  {t("night.schedule")}
                </button>
              </div>
            </div>
          )}
        </div>
      )}
    </section>
  );
}

export default NightPanel;
