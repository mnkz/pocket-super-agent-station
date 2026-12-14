import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { ask, open } from "@tauri-apps/plugin-dialog";
import { useTranslation } from "react-i18next";
import {
  ChevronDown,
  ChevronRight,
  Circle,
  CircleCheck,
  CircleX,
  FileDown,
  ListTodo,
  Loader,
  Lock,
  Play,
  RotateCcw,
  Trash2,
  type LucideIcon,
} from "lucide-react";
import { errMsg } from "../hooks/resource";
import { useToast } from "../hooks/useToast";
import { useIntent } from "../hooks/intents";
import { taskGraphRes, type LaunchReport, type TaskGraph, type TaskItem, type TaskStatus } from "../hooks/taskgraph";
import { ctxProps } from "./ContextMenu";
import { copyAction } from "../hooks/ctxActions";
import TierBadge from "./TierBadge";
import StatusDot, { visualStatus } from "./StatusDot";
import { agentsRes } from "../hooks/data";
import { useSessions } from "../hooks/useSessions";

interface Props {
  projectId: number;
  /** Ouvre le tiroir de l'agent qui exécute la tâche. */
  onOpenAgent: (agentId: number) => void;
}

const STATUS_ICONS: Record<TaskStatus, LucideIcon> = {
  todo: Circle,
  running: Loader,
  done: CircleCheck,
  failed: CircleX,
  blocked: Lock,
};

function StatusBadge({ status }: { status: TaskStatus }) {
  const { t } = useTranslation();
  const Icon = STATUS_ICONS[status];
  return (
    <span className={`task-status task-status--${status}`} data-testid="task-status" data-status={status}>
      <Icon size={12} aria-hidden="true" />
      {t(`tasks.status.${status}`)}
    </span>
  );
}

function TaskRow({
  task,
  busy,
  onRetry,
  onOpenAgent,
}: {
  task: TaskItem;
  busy: boolean;
  onRetry: (id: number) => void;
  onOpenAgent: (agentId: number) => void;
}) {
  const { t } = useTranslation();
  const toast = useToast();
  const sessions = useSessions();
  const agent = (agentsRes.use(task.projectId).data ?? []).find((a) => a.id === task.agentId);
  return (
    <li
      className="task-row"
      data-testid="task-row"
      data-ext-id={task.extId}
      tabIndex={0}
      {...ctxProps(() => [
        ...(agent !== undefined ? [{ id: "open-agent", label: t("ctx.openAgent"), onSelect: () => onOpenAgent(agent.id) }] : []),
        ...(task.status === "failed" ? [{ id: "retry", label: t("ctx.retry"), disabled: busy, onSelect: () => onRetry(task.id) }] : []),
        { id: "copy-title", label: t("ctx.copyTitle"), onSelect: copyAction(t, toast, task.title) },
        { id: "copy-id", label: t("ctx.copyName"), onSelect: copyAction(t, toast, task.extId) },
      ])}
    >
      <div className="task-main">
        <span className="mono small muted task-id">{task.extId}</span>
        <span className="task-title" title={task.detail === "" ? task.title : task.detail}>
          {task.title}
        </span>
      </div>
      <div className="task-meta">
        {task.deps.length > 0 && (
          <span className="mono small muted" title={t("tasks.depsHint")} data-testid="task-deps">
            {t("tasks.deps", { list: task.deps.join(", ") })}
          </span>
        )}
        {task.tier !== null && <TierBadge tier={task.tier} />}
        {agent !== undefined ? (
          <button
            type="button"
            className="btn btn--ghost btn--sm task-agent"
            data-testid="task-agent"
            aria-label={t("tasks.openAgent", { name: agent.name })}
            onClick={() => onOpenAgent(agent.id)}
          >
            <StatusDot
              status={visualStatus(agent.id, sessions, agent.sessionState)}
              label={t(`agents.status.${visualStatus(agent.id, sessions, agent.sessionState)}`)}
            />
            {agent.name}
          </button>
        ) : (
          <span className="muted small">{t("tasks.noAgent")}</span>
        )}
        <StatusBadge status={task.status} />
        {task.status === "failed" && (
          <button
            type="button"
            className="btn btn--ghost"
            disabled={busy}
            data-testid="task-retry"
            onClick={() => onRetry(task.id)}
          >
            <RotateCcw size={14} aria-hidden="true" />
            {t("tasks.retry")}
          </button>
        )}
      </div>
    </li>
  );
}

/** Graphe de tâches importé d'un PRD : un agent par tâche, lancé quand ses dépendances sont finies. */
function TaskGraphPanel({ projectId, onOpenAgent }: Props) {
  const { t } = useTranslation();
  const toast = useToast();
  const res = taskGraphRes.use(projectId);
  const graph: TaskGraph = res.data ?? { tasks: [], auto: false };
  const tasks = graph.tasks;
  const [open_, setOpen] = useState<boolean | null>(null);
  const isOpen = open_ ?? tasks.length > 0;
  const [busy, setBusy] = useState<boolean>(false);
  const [parseError, setParseError] = useState<string>("");

  useEffect(() => {
    const un = listen<number>("taskgraph-changed", (e) => {
      if (e.payload === projectId) void taskGraphRes.reload(projectId);
    });
    return () => {
      void un.then((fn) => fn());
    };
  }, [projectId]);

  const running = tasks.filter((x) => x.status === "running").length;
  const done = tasks.filter((x) => x.status === "done").length;
  const levels = [...new Set(tasks.map((x) => x.level))].sort((a, b) => a - b);

  const guard = async (fn: () => Promise<void>, failed: string) => {
    setBusy(true);
    try {
      await fn();
    } catch (e) {
      toast.error(`${failed} : ${errMsg(e)}`);
    } finally {
      setBusy(false);
    }
  };

  const importFile = async () => {
    const path = await open({
      multiple: false,
      title: t("tasks.pickTitle"),
      filters: [{ name: t("tasks.fileFilter"), extensions: ["md", "markdown", "json", "txt"] }],
    });
    if (typeof path !== "string") return;
    if (tasks.length > 0 && !(await ask(t("tasks.confirmReplace", { count: tasks.length }), { kind: "warning" }))) return;
    setBusy(true);
    setParseError("");
    try {
      const g = await invoke<TaskGraph>("taskgraph_import", { projectId, path, replace: tasks.length > 0 });
      taskGraphRes.set(projectId, g);
      setOpen(true);
      toast.success(t("tasks.imported", { count: g.tasks.length }));
    } catch (e) {
      setParseError(errMsg(e));
    } finally {
      setBusy(false);
    }
  };

  const launch = () =>
    guard(async () => {
      const r = await invoke<LaunchReport>("taskgraph_launch_ready", { projectId });
      await taskGraphRes.reload(projectId);
      if (r.launched.length > 0) toast.success(t("tasks.launched", { count: r.launched.length }));
      else if (!r.limitReached && r.errors.length === 0) toast.info(t("tasks.noneReady"));
      if (r.limitReached) toast.info(t("tasks.limit"));
      r.errors.forEach((m) => toast.error(m));
    }, t("tasks.launchFailed"));

  useIntent("importTasks", projectId, () => void importFile());
  useIntent("launchReady", projectId, () => void launch());

  const setAuto = (on: boolean) =>
    guard(async () => {
      await invoke<boolean>("taskgraph_set_auto", { projectId, on });
      await taskGraphRes.reload(projectId);
    }, t("tasks.autoFailed"));

  const retry = (taskId: number) =>
    guard(async () => {
      await invoke<void>("taskgraph_retry", { taskId });
      await taskGraphRes.reload(projectId);
    }, t("tasks.retryFailed"));

  const clear = async () => {
    if (!(await ask(t("tasks.confirmClear"), { kind: "warning" }))) return;
    await guard(async () => {
      await invoke<void>("taskgraph_clear", { projectId });
      await taskGraphRes.reload(projectId);
      setParseError("");
    }, t("tasks.clearFailed"));
  };

  return (
    <section className="usage rules tasks" aria-label={t("tasks.title")} data-testid="tasks-panel">
      <div className="usage-head">
        <button
          type="button"
          className="usage-toggle"
          aria-expanded={isOpen}
          aria-controls="tasks-body"
          title={t("tasks.toggle")}
          onClick={() => setOpen(!isOpen)}
        >
          {isOpen ? <ChevronDown size={14} aria-hidden="true" /> : <ChevronRight size={14} aria-hidden="true" />}
          <ListTodo size={16} aria-hidden="true" />
          <h2 className="usage-title">{t("tasks.title")}</h2>
          {tasks.length > 0 && (
            <span className="muted small mono" data-testid="tasks-progress">
              {t("tasks.progress", { done, total: tasks.length })}
            </span>
          )}
          {running > 0 && (
            <span className="count-badge" title={t("tasks.runningHint", { count: running })}>
              {running}
            </span>
          )}
        </button>
      </div>
      {isOpen && (
        <div id="tasks-body" className="usage-body">
          <p className="muted small">{t("tasks.intro")}</p>
          <div className="rules-bar">
            <button type="button" className="btn btn--soft" disabled={busy} data-testid="tasks-import" onClick={() => void importFile()}>
              <FileDown size={14} aria-hidden="true" />
              {t("tasks.import")}
            </button>
            <button
              type="button"
              className="btn btn--soft"
              disabled={busy || tasks.length === 0}
              data-testid="tasks-launch"
              onClick={() => void launch()}
            >
              <Play size={14} aria-hidden="true" />
              {t("tasks.launch")}
            </button>
            <label className="bench-check" title={t("tasks.autoHint")}>
              <input
                type="checkbox"
                checked={graph.auto}
                disabled={busy}
                data-testid="tasks-auto"
                onChange={(e) => void setAuto(e.target.checked)}
              />
              <span>{t("tasks.auto")}</span>
            </label>
            {tasks.length > 0 && (
              <button type="button" className="btn btn--ghost" disabled={busy} data-testid="tasks-clear" onClick={() => void clear()}>
                <Trash2 size={14} aria-hidden="true" />
                {t("tasks.clear")}
              </button>
            )}
          </div>
          {parseError !== "" && (
            <p className="alert alert--inline" role="alert" data-testid="tasks-error">
              {parseError}
            </p>
          )}
          {tasks.length === 0 ? (
            <p className="muted small" data-testid="tasks-empty">
              {t("tasks.empty")}
            </p>
          ) : (
            levels.map((lv) => (
              <div key={lv} className="task-level" data-testid={`task-level-${lv}`}>
                <h3 className="usage-h">{t("tasks.level", { n: lv + 1 })}</h3>
                <ul className="tasks-list">
                  {tasks
                    .filter((x) => x.level === lv)
                    .map((x) => (
                      <TaskRow key={x.id} task={x} busy={busy} onRetry={(id) => void retry(id)} onOpenAgent={onOpenAgent} />
                    ))}
                </ul>
              </div>
            ))
          )}
        </div>
      )}
    </section>
  );
}

export default TaskGraphPanel;
