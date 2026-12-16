import { useTranslation } from "react-i18next";
import { useToast } from "../hooks/useToast";
import { useSessions } from "../hooks/useSessions";
import type { Agent } from "../hooks/data";
import { ctxProps } from "./ContextMenu";
import StatusDot, { visualStatus } from "./StatusDot";
import { StatusLine, taskMenu, type TaskPlan } from "./TaskGraphPanel";
import type { PlanLayout } from "./planLayout";

interface Props {
  plan: TaskPlan;
  layout: PlanLayout;
  agents: Agent[];
  /** Position du titre du plan. */
  titleAt: { x: number; y: number };
}

/** Plan de tâches dans le graphe : un nœud par tâche, flèches de dépendance ; en pointillé tant que la tâche n'est pas lancée. */
function PlanNodes({ plan, layout, agents, titleAt }: Props) {
  const { t } = useTranslation();
  const toast = useToast();
  const sessions = useSessions();
  const { tasks, actions } = plan;
  const status = new Map(tasks.map((x) => [x.id, x.status]));
  return (
    <>
      <span className="gcol-label gcol-label--plan" style={{ left: titleAt.x, top: titleAt.y }}>
        {t("graph.colPlan")}
      </span>
      <svg className="gedges" width={1} height={1} aria-hidden="true" data-testid="plan-edges">
        <defs>
          <marker id="arrow-plan" viewBox="0 0 8 8" refX="7" refY="4" markerWidth="7" markerHeight="7" orient="auto">
            <path d="M0 0 L8 4 L0 8 z" className="edge-arrow" />
          </marker>
        </defs>
        {layout.edges.map((e) => {
          const s = status.get(e.to);
          const pending = s === "todo" || s === "blocked";
          return (
            <path
              key={e.key}
              className={`pedge${pending ? " pedge--pending" : ""}${status.get(e.from) === "done" ? " pedge--met" : ""}`}
              d={e.d}
              markerEnd="url(#arrow-plan)"
              data-from={e.from}
              data-to={e.to}
            />
          );
        })}
      </svg>
      {layout.boxes.map((b) => {
        const task = b.task;
        const agent = agents.find((a) => a.id === task.agentId);
        const pending = task.status === "todo" || task.status === "blocked";
        const vs = agent === undefined ? null : visualStatus(agent.id, sessions, agent.sessionState, agent.sessionExit);
        return (
          <div
            key={task.id}
            className={`gnode pnode pnode--${task.status}${pending ? " pnode--pending" : ""}`}
            style={{ left: b.x, top: b.y, width: b.w, height: b.h }}
            tabIndex={0}
            data-testid={`pnode-${task.extId}`}
            data-status={task.status}
            title={task.detail === "" ? task.title : task.detail}
            onClick={(e) => {
              if (agent !== undefined && (e.target as HTMLElement).closest("button") === null) actions.onOpenAgent(agent.id);
            }}
            {...ctxProps(() => taskMenu({ task, all: tasks, agent, actions, t, toast }))}
          >
            <div className="pnode-top">
              <span className="mono small muted">{task.extId}</span>
              <StatusLine task={task} all={tasks} agentName={null} />
            </div>
            <div className="pnode-title">{task.title}</div>
            {agent !== undefined && vs !== null && (
              <button type="button" className="btn btn--ghost btn--sm pnode-agent" aria-label={t("tasks.openAgent", { name: agent.name })} onClick={() => actions.onOpenAgent(agent.id)}>
                <StatusDot status={vs} label={t(`agents.status.${vs}`)} />
                {agent.name}
              </button>
            )}
          </div>
        );
      })}
    </>
  );
}

export default PlanNodes;
