import { useDraft } from "../hooks/useDraft";
import { useEffect, useMemo, useState, type FormEvent } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import {
  AlertTriangle,
  Circle,
  CircleCheck,
  CircleDashed,
  CircleHelp,
  CircleX,
  Clock,
  Coins,
  Flame,
  GitBranch,
  Hash,
  Hourglass,
  LayoutGrid,
  Loader2,
  MessageSquareMore,
  ShieldQuestion,
  RotateCcw,
  Send,
  ShieldCheck,
  Square,
  SquareTerminal,
  Timer,
  Wallet,
  type LucideIcon,
} from "lucide-react";
import "../mission.css";
import { clisRes, projectsRes } from "../hooks/data";
import { DEMO_CLI } from "../hooks/demo";
import { errMsg } from "../hooks/resource";
import { useToast } from "../hooks/useToast";
import { agentModelsRes, listenModels } from "../hooks/models";
import { profilesRes } from "../hooks/profiles";
import { wasteRes } from "../hooks/waste";
import { STATE_ORDER, missionRes, useMissionLive, type MissionAgent, type MissionState } from "../hooks/mission";
import { useNav } from "../hooks/nav";
import { formatDuration, formatTokens, formatUsd } from "../format";
import { useShares, useTodayShare, type Share } from "../hooks/share";
import CostShare, { TodayCost } from "./CostShare";
import RoleBadge from "./RoleBadge";
import { useAdvanced } from "../hooks/advanced";
import { useTrust } from "../hooks/trust";
import { ctxProps } from "./ContextMenu";
import { agentMenu } from "../hooks/ctxActions";

interface Props {
  onOpenTerminal: (sessionId: number) => void;
}

type SortKey = "state" | "cost" | "duration";

const STATE_ICON: Record<MissionState, LucideIcon> = {
  running: Loader2,
  waiting: CircleHelp,
  trust: ShieldQuestion,
  interrupted: CircleDashed,
  done: CircleCheck,
  failed: CircleX,
  stopped: Square,
  queued: Hourglass,
  idle: Circle,
};

const SORTS: readonly SortKey[] = ["state", "cost", "duration"];

/** Durée de la dernière session : en cours jusqu'à maintenant, sinon jusqu'à sa fin. */
export function durationMs(a: MissionAgent, now: number): number | null {
  if (a.startedAt === null) return null;
  const end = a.state === "running" || a.state === "waiting" || a.state === "trust" ? now : (a.endedAt ?? now);
  return Math.max(0, end - a.startedAt);
}

export function budgetPct(a: MissionAgent): number | null {
  return a.limitUsd !== null && a.limitUsd > 0 ? (a.costUsd / a.limitUsd) * 100 : null;
}

function StateTag({ state }: { state: MissionState }) {
  const { t } = useTranslation();
  const Icon = STATE_ICON[state];
  return (
    <span className={`mc-state mc-state--${state}`} data-testid="mc-state">
      <Icon size={12} className={state === "running" ? "spin" : undefined} aria-hidden="true" />
      {t(`mission.state.${state}`)}
    </span>
  );
}

interface CardProps {
  a: MissionAgent;
  now: number;
  cliName: string;
  model: string | null;
  role: Parameters<typeof RoleBadge>[0]["role"] | undefined;
  wasteHigh: boolean;
  share: Share | null | undefined;
  busy: boolean;
  onOpenTerminal: (sessionId: number) => void;
  onOpen: (a: MissionAgent) => void;
  onDiff: (a: MissionAgent) => void;
  onStop: (a: MissionAgent) => void;
  onResume: (a: MissionAgent) => void;
  onReply: (a: MissionAgent, text: string) => Promise<void>;
}

function AgentCard({ a, now, cliName, model, role, wasteHigh, share, busy, onOpenTerminal, onOpen, onDiff, onStop, onResume, onReply }: CardProps) {
  const { t, i18n } = useTranslation();
  const lng = i18n.language;
  const [reply, setReply, clearReply] = useDraft(`reply:${a.id}`);
  const trust = useTrust();
  const toast = useToast();
  const dur = durationMs(a, now);
  const pct = budgetPct(a);
  const running = a.state === "running" || a.state === "waiting" || a.state === "trust";
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (reply.trim() === "") return;
    void onReply(a, reply).then(() => clearReply());
  };
  return (
    <li
      className={`mc-card mc-card--${a.state}`}
      data-testid={`mc-card-${a.id}`}
      data-state={a.state}
      tabIndex={0}
      onClick={(e) => {
        if (!(e.target as HTMLElement).closest("button, a, input, textarea, select")) onOpen(a);
      }}
      {...ctxProps(() =>
        agentMenu({
          t,
          toast,
          agent: a,
          sessions: [],
          lead: [
            ...(a.sessionId !== null ? [{ id: "open", label: t("ctx.open"), onSelect: () => onOpenTerminal(a.sessionId ?? 0) }] : []),
            { id: "diff", label: t("ctx.diff"), onSelect: () => onDiff(a) },
            ...(running && a.sessionId !== null ? [{ id: "stop", label: t("ctx.stop"), disabled: busy, onSelect: () => onStop(a) }] : []),
          ],
          onResume: () => onResume(a),
        }),
      )}
    >
      <div className="mc-card-top">
        <strong className="mc-name" title={a.name}>
          {a.name}
        </strong>
        <StateTag state={a.state} />
      </div>
      <div className="mc-meta mono small muted">
        <span className="mc-project" title={a.projectName}>
          {a.projectName}
        </span>
        <span aria-hidden="true">·</span>
        <GitBranch size={11} aria-hidden="true" />
        <span className="mc-branch" title={a.branch}>
          {a.branch}
        </span>
      </div>
      <div className="mc-model">
        <span className="mono small">
          <span>{cliName}</span>
          {model !== null && (
            <>
              <span className="muted" aria-hidden="true">
                {" · "}
              </span>
              <span>{model}</span>
            </>
          )}
        </span>
        {role !== undefined && <RoleBadge role={role} />}
      </div>
      <dl className="mc-stats mono small">
        <div title={t("mission.duration")}>
          <dt className="sr-only">{t("mission.duration")}</dt>
          <dd>
            <Timer size={12} aria-hidden="true" />
            {dur === null ? "—" : formatDuration(dur)}
          </dd>
        </div>
        <div title={t("mission.tokens")}>
          <dt className="sr-only">{t("mission.tokens")}</dt>
          <dd>
            <Hash size={12} aria-hidden="true" />
            {formatTokens(a.tokens, lng)}
          </dd>
        </div>
        <div title={a.costLive ? t("budget.liveHint") : t("mission.cost")} className={a.costLive ? "mc-live" : undefined}>
          <dt className="sr-only">{t("mission.cost")}</dt>
          <dd data-testid={`mc-cost-${a.id}`}>
            {a.costLive ? <span className="dot dot--running" aria-hidden="true" /> : <Wallet size={12} aria-hidden="true" />}
            {a.costPartial && a.costUsd === 0 ? "—" : <CostShare usd={a.costUsd} share={share} />}
          </dd>
        </div>
      </dl>
      {(wasteHigh || (pct !== null && pct >= 80)) && (
        <div className="mc-alerts">
          {wasteHigh && (
            <span className="waste-badge" title={t("mission.wasteHint")} data-testid={`mc-waste-${a.id}`}>
              <Flame size={11} aria-hidden="true" />
              {t("waste.badge")}
            </span>
          )}
          {pct !== null && pct >= 80 && (
            <span
              className={`mc-budget ${pct >= 100 ? "mc-budget--limit" : ""}`}
              title={t("mission.budgetHint", { spent: formatUsd(a.costUsd, lng), limit: formatUsd(a.limitUsd ?? 0, lng) })}
              data-testid={`mc-budget-${a.id}`}
            >
              <AlertTriangle size={11} aria-hidden="true" />
              {pct >= 100 ? t("mission.budgetLimit") : t("mission.budgetWarn", { pct: Math.round(pct) })}
            </span>
          )}
        </div>
      )}
      <p className={`mc-line mono small${a.lastLine === null ? " muted" : ""}`} title={a.lastLine ?? undefined}>
        {a.lastLine ?? t("mission.noOutput")}
      </p>
      {a.permission && (
        <p className="mc-line small" data-testid={`mc-permission-${a.id}`}>
          <ShieldQuestion size={13} aria-hidden="true" /> {t("mission.permission")}
        </p>
      )}
      {a.ask !== null && (
        <form className="mc-ask" onSubmit={submit} data-testid={`mc-ask-${a.id}`}>
          <p className="mc-ask-q">
            <MessageSquareMore size={13} aria-hidden="true" />
            <span>{a.ask.text}</span>
          </p>
          <div className="mc-ask-row">
            <input
              type="text"
              value={reply}
              onChange={(e) => setReply(e.target.value)}
              placeholder={t("mission.replyPlaceholder")}
              aria-label={t("mission.replyLabel", { name: a.name })}
              disabled={busy}
            />
            <button type="submit" className="btn btn--sm btn--primary" disabled={busy || reply.trim() === ""}>
              {busy ? <Loader2 size={13} className="spin" aria-hidden="true" /> : <Send size={13} aria-hidden="true" />}
              {t("mission.send")}
            </button>
          </div>
        </form>
      )}
      <div className="mc-actions">
        {a.sessionId !== null && (
          <button
            type="button"
            className="btn btn--sm btn--soft"
            data-testid={`mc-open-${a.id}`}
            onClick={() => onOpenTerminal(a.sessionId ?? 0)}
          >
            <SquareTerminal size={13} aria-hidden="true" />
            {t("mission.open")}
          </button>
        )}
        {a.state === "trust" && a.sessionId !== null && (
          <button
            type="button"
            className="btn btn--sm btn--primary"
            data-testid={`mc-trust-${a.id}`}
            title={t("trust.hint")}
            disabled={busy || trust.busy}
            onClick={() => void trust.accept(a.projectId, a.sessionId ?? 0)}
          >
            <ShieldCheck size={13} aria-hidden="true" />
            {t("trust.button")}
          </button>
        )}
        {a.state === "interrupted" && a.reviewState === null && (
          <button
            type="button"
            className="btn btn--sm btn--primary"
            data-testid={`mc-resume-${a.id}`}
            disabled={busy}
            onClick={() => onResume(a)}
          >
            <RotateCcw size={13} aria-hidden="true" />
            {t("mission.resume")}
          </button>
        )}
      </div>
    </li>
  );
}

function MissionControl({ onOpenTerminal }: Props) {
  const advanced = useAdvanced();
  const { openAgent } = useNav();
  const { t } = useTranslation();
  const toast = useToast();
  useMissionLive(2000);
  const overview = missionRes.use("all");
  const data = overview.data;
  const shares = useShares(
    (data?.agents ?? []).flatMap((a) =>
      a.costUsd > 0 && !a.costPartial ? [{ key: String(a.id), cliId: a.cliId, projectId: a.projectId, usd: a.costUsd }] : [],
    ),
  );
  const todayShare = useTodayShare(null, true);
  const agents = useMemo(() => data?.agents ?? [], [data]);
  const projects = projectsRes.use("all").data ?? [];
  const clis = clisRes.use("all").data ?? [];
  const profiles = profilesRes.use("all").data ?? [];
  const models = agentModelsRes.useLoaded();
  const wastes = wasteRes.useLoaded();
  const [state, setState] = useState<MissionState | "all">("all");
  const [project, setProject] = useState<string>("all");
  const [cli, setCli] = useState<string>("all");
  const [sort, setSort] = useState<SortKey>("state");
  const [now, setNow] = useState<number>(() => Date.now());
  const [busy, setBusy] = useState<ReadonlySet<number>>(new Set());
  const [answered, setAnswered] = useState<ReadonlySet<number>>(new Set());

  useEffect(() => {
    listenModels();
    const id = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(id);
  }, []);

  // Modèles et gaspillage : réutilisent les ressources par projet, chargées au besoin.
  const projectKey = [...new Set(agents.map((a) => a.projectId))].join(",");
  useEffect(() => {
    for (const id of projectKey === "" ? [] : projectKey.split(",").map(Number)) {
      if (!agentModelsRes.peek(id).started) void agentModelsRes.reload(id);
      if (!wasteRes.peek(id).started) void wasteRes.reload(id);
    }
  }, [projectKey]);

  const modelOf = useMemo(
    () => new Map(models.flat().map((m) => [m.agentId, m.label])),
    [models],
  );
  const wasteHigh = useMemo(
    () => new Set(wastes.flatMap((w) => w.agents.filter((x) => x.severity === "high").map((x) => x.agentId))),
    [wastes],
  );
  const cliName = (id: string | null): string => (id === null ? t("agents.shell") : id === DEMO_CLI ? t("demo.cliName") : (clis.find((c) => c.id === id)?.name ?? id));
  const roleOf = (a: MissionAgent) => profiles.find((p) => p.id === a.profileId)?.role;

  const shown = useMemo(() => {
    const list = agents.filter(
      (a) =>
        (state === "all" || a.state === state) &&
        (project === "all" || String(a.projectId) === project) &&
        (cli === "all" || (a.cliId ?? "") === cli),
    );
    const byState = (a: MissionAgent) => STATE_ORDER.indexOf(a.state);
    return list.sort((x, y) => {
      if (sort === "cost") return y.costUsd - x.costUsd || byState(x) - byState(y);
      if (sort === "duration") return (durationMs(y, now) ?? -1) - (durationMs(x, now) ?? -1) || byState(x) - byState(y);
      return byState(x) - byState(y) || y.costUsd - x.costUsd;
    });
  }, [agents, state, project, cli, sort, now]);

  const withBusy = async (id: number, fn: () => Promise<void>) => {
    setBusy((cur) => new Set(cur).add(id));
    try {
      await fn();
    } finally {
      setBusy((cur) => {
        const next = new Set(cur);
        next.delete(id);
        return next;
      });
      void missionRes.reload("all");
    }
  };

  const stop = (a: MissionAgent) =>
    withBusy(a.id, async () => {
      try {
        await invoke<void>("kill_terminal", { id: a.sessionId });
        toast.info(t("mission.stopped", { name: a.name }));
      } catch (e: unknown) {
        toast.error(`${t("mission.stopFailed")} : ${errMsg(e)}`);
      }
    });

  const resume = (a: MissionAgent) =>
    withBusy(a.id, async () => {
      try {
        const o = await invoke<{ native: boolean }>("resume_agent_cmd", { agentId: a.id });
        toast.info(t(o.native ? "resume.resumedNative" : "resume.resumedFallback", { name: a.name }));
      } catch (e: unknown) {
        toast.error(`${t("resume.failed")} : ${errMsg(e)}`);
      }
    });

  // Réponse à `ask_user` : comme le chat pour l'orchestrateur, sinon directement dans le terminal de l'agent.
  const reply = (a: MissionAgent, text: string) =>
    withBusy(a.id, async () => {
      try {
        if (roleOf(a) === "orchestrator") await invoke("send_chat", { projectId: a.projectId, text });
        else await invoke("submit_terminal", { id: a.sessionId, text: text.trim() });
        if (a.ask !== null) {
          const id = a.ask.messageId;
          setAnswered((cur) => new Set(cur).add(id));
        }
        toast.success(t("mission.replied", { name: a.name }));
      } catch (e: unknown) {
        toast.error(`${t("mission.replyFailed")} : ${errMsg(e)}`);
      }
    });

  const diff = (a: MissionAgent) => {
    openAgent(a.projectId, a.id, { tab: "diff", projectTab: "request" });
  };

  const visible = shown.map((a) => (a.ask !== null && answered.has(a.ask.messageId) ? { ...a, ask: null } : a));
  const asks = agents.filter((a) => a.ask !== null && !answered.has(a.ask.messageId)).length;
  const failed = overview.data === undefined && !overview.loading && overview.error !== "";
  const cliChoices = [...new Set(agents.map((a) => a.cliId ?? ""))];

  return (
    <section className="mission" aria-label={t("mission.title")} data-testid="mission-control">
      <header className="mission-head">
        <h1 className="mission-title">
          <LayoutGrid size={18} aria-hidden="true" />
          {t("mission.title")}
        </h1>
        <ul className="mc-counters" aria-label={t("mission.counters")}>
          <li data-testid="mc-active">
            <Loader2 size={14} className={(data?.active ?? 0) > 0 ? "spin" : undefined} aria-hidden="true" />
            <strong className="mono">{data?.active ?? 0}</strong>
            <span>{t("mission.active")}</span>
          </li>
          <li data-testid="mc-today">
            <Coins size={14} aria-hidden="true" />
            <strong className="mono">
              <TodayCost usd={data?.costTodayUsd ?? 0} today={todayShare} testId="mc-today-cost" />
            </strong>
            <span>{t("mission.today")}</span>
          </li>
          <li data-testid="mc-asks" className={asks > 0 ? "mc-counter--alert" : undefined}>
            <CircleHelp size={14} aria-hidden="true" />
            <strong className="mono">{asks}</strong>
            <span>{t("mission.asks", { count: asks })}</span>
          </li>
        </ul>
      </header>
      <div className="mc-filters" role="group" aria-label={t("mission.filters")}>
        <label className="mc-filter">
          <span>{t("mission.filterState")}</span>
          <select value={state} onChange={(e) => setState(e.target.value as MissionState | "all")} data-testid="mc-filter-state">
            <option value="all">{t("mission.all")}</option>
            {STATE_ORDER.map((s) => (
              <option key={s} value={s}>
                {t(`mission.state.${s}`)}
              </option>
            ))}
          </select>
        </label>
        <label className="mc-filter">
          <span>{t("mission.filterProject")}</span>
          <select value={project} onChange={(e) => setProject(e.target.value)} data-testid="mc-filter-project">
            <option value="all">{t("mission.all")}</option>
            {projects.map((p) => (
              <option key={p.id} value={String(p.id)}>
                {p.name}
              </option>
            ))}
          </select>
        </label>
        <label className="mc-filter">
          <span>{t("mission.filterCli")}</span>
          <select value={cli} onChange={(e) => setCli(e.target.value)} data-testid="mc-filter-cli">
            <option value="all">{t("mission.all")}</option>
            {cliChoices.map((c) => (
              <option key={c} value={c}>
                {c === "" ? t("agents.shell") : cliName(c)}
              </option>
            ))}
          </select>
        </label>
        <label className="mc-filter mc-filter--sort">
          <span>{t("mission.sort")}</span>
          <select value={sort} onChange={(e) => setSort(e.target.value as SortKey)} data-testid="mc-sort">
            {SORTS.map((s) => (
              <option key={s} value={s}>
                {t(`mission.sortBy.${s}`)}
              </option>
            ))}
          </select>
        </label>
        <span className="mono small muted mc-count" role="status">
          {t("mission.shown", { shown: visible.length, total: agents.length })}
        </span>
      </div>
      {failed && <p role="alert" className="alert">{`${t("mission.loadFailed")} : ${overview.error}`}</p>}
      {data === undefined && overview.loading && (
        <div className="skeleton-list" role="status" aria-label={t("mission.loading")}>
          <span className="skeleton skeleton-node" />
        </div>
      )}
      {data !== undefined && visible.length === 0 ? (
        <div className="empty empty--big">
          <Clock size={32} aria-hidden="true" />
          <strong>{agents.length === 0 ? t("mission.empty") : t("mission.noMatch")}</strong>
          <p className="muted">{agents.length === 0 ? t("mission.emptyHint") : t("mission.noMatchHint")}</p>
        </div>
      ) : (
        <ul className="mc-grid" data-testid="mc-grid">
          {visible.map((a) => (
            <AgentCard
              key={a.id}
              a={a}
              now={now}
              cliName={cliName(a.cliId)}
              model={modelOf.get(a.id) ?? null}
              role={roleOf(a)}
              wasteHigh={advanced && wasteHigh.has(a.id)}
              share={shares.get(String(a.id))}
              busy={busy.has(a.id)}
              onOpenTerminal={onOpenTerminal}
              onOpen={(x) => openAgent(x.projectId, x.id)}
              onDiff={diff}
              onStop={(x) => void stop(x)}
              onResume={(x) => void resume(x)}
              onReply={reply}
            />
          ))}
        </ul>
      )}
    </section>
  );
}

export default MissionControl;
