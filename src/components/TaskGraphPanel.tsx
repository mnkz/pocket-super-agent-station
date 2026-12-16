import { useEffect, useId, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import { askConfirm } from "../hooks/confirm";
import { useTranslation } from "react-i18next";
import {
  ChevronDown,
  ChevronRight,
  Circle,
  CircleCheck,
  CircleStop,
  CircleX,
  FileDown,
  ListTodo,
  Loader,
  Lock,
  MoreHorizontal,
  Plus,
  type LucideIcon,
} from "lucide-react";
import { errMsg } from "../hooks/resource";
import { useToast } from "../hooks/useToast";
import { useIntent } from "../hooks/intents";
import { taskGraphRes, type LaunchReport, type TaskGraph, type TaskItem, type TaskStatus } from "../hooks/taskgraph";
import { ctxProps, openContextMenu, type MenuItem } from "./ContextMenu";
import { copyAction } from "../hooks/ctxActions";
import TierBadge from "./TierBadge";
import StatusDot, { visualStatus } from "./StatusDot";
import type { TFunction } from "i18next";
import { agentsRes, type Agent } from "../hooks/data";
import { useSessions } from "../hooks/useSessions";
import { bestofStart } from "../hooks/bestof";
import { clisRes, launchable } from "../hooks/data";
import { formatDuration, formatUsd } from "../format";

interface Props {
  plan: TaskPlan;
}

export const STATUS_ICONS: Record<TaskStatus, LucideIcon> = {
  todo: Circle,
  running: Loader,
  done: CircleCheck,
  failed: CircleX,
  blocked: Lock,
  stopped: CircleStop,
};

type Editing = { kind: "add" } | { kind: "edit"; task: TaskItem } | null;

/** Dépendances d'une tâche qui ne sont pas encore terminées. */
export function pendingDeps(task: TaskItem, all: TaskItem[]): string[] {
  return task.deps.filter((d) => all.find((x) => x.extId === d)?.status !== "done");
}

export function StatusLine({ task, all, agentName }: { task: TaskItem; all: TaskItem[]; agentName: string | null }) {
  const { t } = useTranslation();
  const Icon = STATUS_ICONS[task.status];
  // Un agent nommé d'après sa tâche (« T1 Écrire… ») répéterait le titre : on n'affiche que l'état.
  if (agentName !== null && agentName.startsWith(`${task.extId} `)) agentName = null;
  const waiting = pendingDeps(task, all).join(", ");
  let label: string;
  if (task.status === "todo") label = waiting === "" ? t("tasks.line.ready") : t("tasks.line.waits", { list: waiting });
  else if (task.status === "blocked") label = t("tasks.line.blocked", { list: waiting });
  else if (task.status === "running") label = agentName === null ? t("tasks.line.running") : t("tasks.line.runningBy", { name: agentName });
  else if (task.status === "done") label = agentName === null ? t("tasks.line.doneByOrchestrator") : t("tasks.line.doneBy", { name: agentName });
  else if (task.status === "stopped") label = t("tasks.line.stopped");
  else label = t("tasks.line.failed");
  return (
    <span className={`task-status task-status--${task.status}`} data-testid="task-status" data-status={task.status}>
      <Icon size={12} aria-hidden="true" />
      {label}
    </span>
  );
}

export interface RowActions {
  busy: boolean;
  onOpenAgent: (agentId: number) => void;
  onRetry: (id: number) => void;
  onLaunch: (id: number) => void;
  onSkip: (id: number) => void;
  onEdit: (task: TaskItem) => void;
  onDelete: (task: TaskItem) => void;
  onBestOf: (task: TaskItem) => void;
}

/** Entrées du menu clic droit d'une tâche (liste et graphe). */
export function taskMenu({
  task,
  all,
  agent,
  actions,
  t,
  toast,
}: {
  task: TaskItem;
  all: TaskItem[];
  agent: Agent | undefined;
  actions: RowActions;
  t: TFunction;
  toast: ReturnType<typeof useToast>;
}): MenuItem[] {
  const { busy, onOpenAgent } = actions;
  const ready = task.status === "todo" && pendingDeps(task, all).length === 0;
  const editable = task.status !== "running" && task.status !== "done";
    const items: MenuItem[] = [];
    if (agent !== undefined) items.push({ id: "open-agent", label: t("ctx.openAgent"), onSelect: () => onOpenAgent(agent.id) });
    if (task.status === "todo") items.push({ id: "launch", label: t("tasks.menu.launchNow"), disabled: busy || !ready, onSelect: () => actions.onLaunch(task.id) });
    if (task.status === "failed" || task.status === "blocked" || task.status === "stopped") items.push({ id: "retry", label: t("tasks.menu.retry"), disabled: busy, onSelect: () => actions.onRetry(task.id) });
    if (editable) items.push({ id: "skip", label: t("tasks.menu.skip"), disabled: busy, onSelect: () => actions.onSkip(task.id) });
    if (task.status !== "running") items.push({ id: "bestof", label: t("tasks.menu.bestOf"), disabled: busy, onSelect: () => actions.onBestOf(task) });
    if (editable) {
      items.push({ kind: "separator", id: "sep-edit" });
      items.push({ id: "edit", label: t("tasks.menu.edit"), onSelect: () => actions.onEdit(task) });
      items.push({ id: "deps", label: t("tasks.menu.deps"), onSelect: () => actions.onEdit(task) });
    }
    items.push({ kind: "separator", id: "sep-copy" });
    items.push({ id: "copy-title", label: t("ctx.copyTitle"), onSelect: copyAction(t, toast, task.title) });
    items.push({ id: "copy-id", label: t("ctx.copyName"), onSelect: copyAction(t, toast, task.extId) });
    if (task.status !== "running") {
      items.push({ kind: "separator", id: "sep-del" });
      items.push({ id: "delete", label: t("tasks.menu.delete"), danger: true, disabled: busy, onSelect: () => actions.onDelete(task) });
    }
    return items;
}

function TaskRow({ task, all, actions }: { task: TaskItem; all: TaskItem[]; actions: RowActions }) {
  const { t, i18n } = useTranslation();
  const toast = useToast();
  const sessions = useSessions();
  const { onOpenAgent } = actions;
  const agent = (agentsRes.use(task.projectId).data ?? []).find((a) => a.id === task.agentId);
  const agentName = agent?.name ?? task.agentName;
  const measures = [
    task.durationSecs !== null ? formatDuration(task.durationSecs * 1000) : null,
    task.costUsd > 0 ? formatUsd(task.costUsd, i18n.language) : null,
  ].filter((x): x is string => x !== null);
  return (
    <li
      className={`task-row${agent !== undefined ? " task-row--link" : ""}`}
      data-testid="task-row"
      data-ext-id={task.extId}
      tabIndex={0}
      onClick={(e) => {
        if (agent !== undefined && (e.target as HTMLElement).closest("button") === null) onOpenAgent(agent.id);
      }}
      {...ctxProps(() => taskMenu({ task, all, agent, actions, t, toast }))}
    >
      <div className="task-main">
        <span className="mono small muted task-id">{task.extId}</span>
        <span className="task-title" title={task.detail === "" ? task.title : task.detail}>
          {task.title}
        </span>
      </div>
      <div className="task-meta">
        {measures.length > 0 && (
          <span className="mono small muted" data-testid="task-measures">
            {measures.join(" · ")}
          </span>
        )}
        {task.tier !== null && <TierBadge tier={task.tier} />}
        {agent !== undefined && (
          <button
            type="button"
            className="btn btn--ghost btn--sm task-agent"
            data-testid="task-agent"
            aria-label={t("tasks.openAgent", { name: agent.name })}
            onClick={() => onOpenAgent(agent.id)}
          >
            <StatusDot
              status={visualStatus(agent.id, sessions, agent.sessionState, agent.sessionExit)}
              label={t(`agents.status.${visualStatus(agent.id, sessions, agent.sessionState, agent.sessionExit)}`)}
            />
            {agent.name}
          </button>
        )}
        <StatusLine task={task} all={all} agentName={agentName} />
      </div>
    </li>
  );
}

/** Formulaire d'ajout ou de modification d'une tâche : titre, consigne, dépendances. */
function TaskForm({
  editing,
  all,
  busy,
  onSave,
  onCancel,
}: {
  editing: NonNullable<Editing>;
  all: TaskItem[];
  busy: boolean;
  onSave: (title: string, detail: string, deps: string[]) => void;
  onCancel: () => void;
}) {
  const { t } = useTranslation();
  const uid = useId();
  const task = editing.kind === "edit" ? editing.task : null;
  const [title, setTitle] = useState<string>(task?.title ?? "");
  const [detail, setDetail] = useState<string>(task?.detail ?? "");
  const [deps, setDeps] = useState<string[]>(task?.deps ?? []);
  const others = all.filter((x) => x.id !== task?.id);
  const toggle = (id: string) => setDeps((cur) => (cur.includes(id) ? cur.filter((d) => d !== id) : [...cur, id]));
  return (
    <form
      className="task-form"
      data-testid="task-form"
      onSubmit={(e) => {
        e.preventDefault();
        onSave(title, detail, deps);
      }}
    >
      <div className="field">
        <label htmlFor={`${uid}-title`} className="small muted">
          {t("tasks.form.title")}
        </label>
        <input id={`${uid}-title`} type="text" value={title} data-testid="task-form-title" autoFocus onChange={(e) => setTitle(e.target.value)} />
      </div>
      <div className="field">
        <label htmlFor={`${uid}-detail`} className="small muted">
          {t("tasks.form.detail")}
        </label>
        <textarea id={`${uid}-detail`} rows={3} value={detail} data-testid="task-form-detail" onChange={(e) => setDetail(e.target.value)} />
      </div>
      {others.length > 0 && (
        <fieldset className="task-form-deps">
          <legend className="small muted">{t("tasks.form.deps")}</legend>
          {others.map((o) => (
            <label key={o.id} className="bench-check">
              <input type="checkbox" checked={deps.includes(o.extId)} data-testid={`task-form-dep-${o.extId}`} onChange={() => toggle(o.extId)} />
              <span>
                {o.extId} · {o.title}
              </span>
            </label>
          ))}
        </fieldset>
      )}
      <div className="rules-bar">
        <button type="submit" className="btn btn--soft" disabled={busy || title.trim() === ""} data-testid="task-form-save">
          {t("tasks.form.save")}
        </button>
        <button type="button" className="btn btn--ghost" onClick={onCancel}>
          {t("tasks.form.cancel")}
        </button>
      </div>
    </form>
  );
}

/** État et actions du plan de la demande, partagés par le graphe et la liste repliée. */
export function useTaskPlan(projectId: number, onOpenAgent: (agentId: number) => void) {
  const { t } = useTranslation();
  const toast = useToast();
  const res = taskGraphRes.use(projectId);
  const graph: TaskGraph = res.data ?? { tasks: [], auto: true };
  const tasks = graph.tasks;
  const clis = (clisRes.use("all").data ?? []).filter(launchable);
  const [busy, setBusy] = useState<boolean>(false);
  const [parseError, setParseError] = useState<string>("");
  const [editing, setEditing] = useState<Editing>(null);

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
    if (tasks.length > 0 && !(await askConfirm(t("tasks.confirmReplace", { count: tasks.length })))) return;
    setBusy(true);
    setParseError("");
    try {
      const g = await invoke<TaskGraph>("taskgraph_import", { projectId, path, replace: tasks.length > 0 });
      taskGraphRes.set(projectId, g);
      toast.success(t("tasks.imported", { count: g.tasks.length }));
    } catch (e) {
      setParseError(errMsg(e));
    } finally {
      setBusy(false);
    }
  };

  const report = async (r: LaunchReport) => {
    await taskGraphRes.reload(projectId);
    if (r.launched.length > 0) toast.success(t("tasks.launched", { count: r.launched.length }));
    else if (!r.limitReached && r.errors.length === 0) toast.info(t("tasks.noneReady"));
    if (r.limitReached) toast.info(t("tasks.limit"));
    r.errors.forEach((m) => toast.error(m));
  };

  const launch = () =>
    guard(async () => report(await invoke<LaunchReport>("taskgraph_launch_ready", { projectId })), t("tasks.launchFailed"));

  const launchTask = (taskId: number) =>
    guard(async () => report(await invoke<LaunchReport>("taskgraph_launch_task", { taskId })), t("tasks.launchFailed"));

  useIntent("importTasks", projectId, () => void importFile());
  useIntent("launchReady", projectId, () => void launch());

  const setAuto = (on: boolean) =>
    guard(async () => {
      await invoke<boolean>("taskgraph_set_auto", { projectId, on });
      await taskGraphRes.reload(projectId);
    }, t("tasks.autoFailed"));

  const call = (cmd: string, args: Record<string, unknown>, failed: string) =>
    guard(async () => {
      await invoke<void>(cmd, args);
      await taskGraphRes.reload(projectId);
    }, failed);

  const clear = async () => {
    if (!(await askConfirm(t("tasks.confirmClear")))) return;
    await guard(async () => {
      await invoke<void>("taskgraph_clear", { projectId });
      await taskGraphRes.reload(projectId);
      setParseError("");
    }, t("tasks.clearFailed"));
  };

  const remove = async (task: TaskItem) => {
    if (!(await askConfirm(t("tasks.confirmDelete", { id: task.extId, title: task.title })))) return;
    await call("taskgraph_delete", { taskId: task.id }, t("tasks.deleteFailed"));
  };

  const bestOf = (task: TaskItem) =>
    guard(async () => {
      if (clis.length < 2) {
        toast.info(t("tasks.bestOfNeedsTwo"));
        return;
      }
      const text = task.detail.trim() === "" ? task.title : `${task.title}\n\n${task.detail}`;
      await bestofStart({ projectId, task: text, clis: clis.slice(0, 2).map((c) => c.id), tier: null, testCommand: null });
      toast.success(t("tasks.bestOfStarted", { id: task.extId }));
    }, t("tasks.bestOfFailed"));

  const save = (title: string, detail: string, deps: string[]) => {
    const e = editing;
    if (e === null) return;
    void guard(async () => {
      if (e.kind === "add") {
        await invoke<TaskItem>("taskgraph_add", { projectId, title, detail, deps });
      } else {
        const same = (a: string[], b: string[]) => a.length === b.length && a.every((x) => b.includes(x));
        if (title.trim() !== e.task.title || detail.trim() !== e.task.detail) await invoke<void>("taskgraph_edit", { taskId: e.task.id, title, detail });
        if (!same(deps, e.task.deps)) await invoke<void>("taskgraph_set_deps", { taskId: e.task.id, deps });
      }
      await taskGraphRes.reload(projectId);
      setEditing(null);
    }, t("tasks.saveFailed"));
  };

  const openMenu = (el: HTMLElement) => {
    const r = el.getBoundingClientRect();
    const items: MenuItem[] = [
      graph.auto
        ? { id: "pause", label: t("tasks.menu.pause"), disabled: busy, onSelect: () => setAuto(false) }
        : { id: "resume", label: t("tasks.menu.resume"), disabled: busy, onSelect: () => setAuto(true) },
      { id: "launch", label: t("tasks.menu.launchReady"), disabled: busy || tasks.length === 0, onSelect: () => launch() },
      { id: "import", label: t("tasks.menu.import"), disabled: busy, onSelect: () => importFile() },
      { kind: "separator", id: "sep" },
      { id: "clear", label: t("tasks.menu.clear"), danger: true, disabled: busy || tasks.length === 0, onSelect: () => clear() },
    ];
    openContextMenu({ x: r.left, y: r.bottom + 4 }, items, el);
  };

  const actions: RowActions = {
    busy,
    onOpenAgent,
    onRetry: (id) => void call("taskgraph_retry", { taskId: id }, t("tasks.retryFailed")),
    onLaunch: (id) => void launchTask(id),
    onSkip: (id) => void call("taskgraph_skip", { taskId: id }, t("tasks.skipFailed")),
    onEdit: (task) => setEditing({ kind: "edit", task }),
    onDelete: (task) => void remove(task),
    onBestOf: (task) => void bestOf(task),
  };
  return { graph, tasks, running, done, busy, parseError, editing, setEditing, importFile, launch, openMenu, save, actions, clear };
}

export type TaskPlan = ReturnType<typeof useTaskPlan>;

/** Plan de la demande en liste, replié sous le graphe : ajout, import, menu « … » et formulaire. */
function TaskGraphPanel({ plan }: Props) {
  const { t } = useTranslation();
  const { graph, tasks, running, done, busy, parseError, editing, setEditing, importFile, openMenu, save, actions } = plan;
  const [open_, setOpen] = useState<boolean | null>(null);
  const isOpen = open_ ?? tasks.length === 0;
  const root = useRef<HTMLElement | null>(null);
  useEffect(() => {
    if (editing !== null) root.current?.scrollIntoView({ block: "nearest", behavior: "smooth" });
  }, [editing]);
  const shown = isOpen || editing !== null;

  return (
    <section ref={root} className="usage rules tasks" aria-label={t("tasks.title")} data-testid="tasks-panel">
      <div className="usage-head">
        <button
          type="button"
          className="usage-toggle"
          aria-expanded={shown}
          aria-controls="tasks-body"
          title={t("tasks.toggle")}
          onClick={() => setOpen(!isOpen)}
        >
          {shown ? <ChevronDown size={14} aria-hidden="true" /> : <ChevronRight size={14} aria-hidden="true" />}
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
          {tasks.length > 0 && !graph.auto && (
            <span className="muted small" data-testid="tasks-paused">
              {t("tasks.paused")}
            </span>
          )}
        </button>
      </div>
      {shown && (
        <div id="tasks-body" className="usage-body">
          <p className="muted small">{t("tasks.intro")}</p>
          <div className="rules-bar">
            <button type="button" className="btn btn--soft" disabled={busy} data-testid="tasks-add" onClick={() => setEditing({ kind: "add" })}>
              <Plus size={14} aria-hidden="true" />
              {t("tasks.add")}
            </button>
            {tasks.length === 0 && (
              <button type="button" className="btn btn--soft" disabled={busy} data-testid="tasks-import" onClick={() => void importFile()}>
                <FileDown size={14} aria-hidden="true" />
                {t("tasks.import")}
              </button>
            )}
            <button
              type="button"
              className="btn btn--ghost"
              aria-haspopup="menu"
              aria-label={t("tasks.menu.label")}
              title={t("tasks.menu.label")}
              data-testid="tasks-menu"
              onClick={(e) => openMenu(e.currentTarget)}
            >
              <MoreHorizontal size={16} aria-hidden="true" />
            </button>
          </div>
          {parseError !== "" && (
            <p className="alert alert--inline" role="alert" data-testid="tasks-error">
              {parseError}
            </p>
          )}
          {editing !== null && (
            <TaskForm
              key={editing.kind === "edit" ? editing.task.id : "add"}
              editing={editing}
              all={tasks}
              busy={busy}
              onSave={save}
              onCancel={() => setEditing(null)}
            />
          )}
          {tasks.length === 0 ? (
            <p className="muted small" data-testid="tasks-empty">
              {t("tasks.empty")}
            </p>
          ) : (
            <ul className="tasks-list">
              {tasks.map((x) => (
                <TaskRow key={x.id} task={x} all={tasks} actions={actions} />
              ))}
            </ul>
          )}
        </div>
      )}
    </section>
  );
}

export default TaskGraphPanel;
