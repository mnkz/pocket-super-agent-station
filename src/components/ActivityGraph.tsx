import { useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useTranslation } from "react-i18next";
import { Activity, AlertTriangle, Ban, Columns2, FolderGit2, GitBranch, GitMerge, Globe, Hourglass, RotateCcw, ScanSearch, ShieldCheck, ShieldQuestion } from "lucide-react";
import { agentsRes, clisRes, type Agent } from "../hooks/data";
import { byAgentRes, sumTotals, totalTokens, type Totals } from "../hooks/usage";
import { formatTokens, formatUsd } from "../format";
import { useShares } from "../hooks/share";
import CostShare from "./CostShare";
import UsagePanel from "./UsagePanel";
import RulesPanel from "./RulesPanel";
import ProjectTypePanel from "./ProjectTypePanel";
import WasteBadge from "./WasteBadge";
import StationPanel from "./StationPanel";
import AuditPanel from "./AuditPanel";
import AutonomyBar, { AutonomyBadge } from "./AutonomyBar";
import BestOfPanel from "./BestOfPanel";
import NightPanel from "./NightPanel";
import TaskGraphPanel from "./TaskGraphPanel";
import { stationRes } from "../hooks/station";
import { useTrust } from "../hooks/trust";
import { useSessions } from "../hooks/useSessions";
import { useIntent } from "../hooks/intents";
import DiffView from "./DiffView";
import PreviewPanel, { type PreviewTarget } from "./PreviewPanel";
import { firstByAgent, previewsRes } from "../hooks/preview";
import { profilesRes } from "../hooks/profiles";
import RoleBadge, { RoleIcon } from "./RoleBadge";
import GraphCanvas, { type MiniRect } from "./GraphCanvas";
import { ROW, layoutGraph, type LNode } from "./graphLayout";
import { agentModelsRes, listenModels, type AgentModel } from "../hooks/models";
import TierBadge from "./TierBadge";
import StatusDot, { visualStatus } from "./StatusDot";
import ChatPanel from "./ChatPanel";
import { DemoCostLine } from "./DemoBar";
import { DEMO_CLI, demoRes } from "../hooks/demo";
import ResumeBanner, { useResume } from "./ResumeBanner";
import { budgetRes, liveRes, type BudgetStatus } from "../hooks/live";
import { conflictsRes, type ConflictReport, type PairKind } from "../hooks/conflicts";
import type { SessionInfo } from "../hooks/useSessions";

interface Props {
  project: { id: number; name: string; path: string } | null;
  /** Incrémenté quand la liste des agents change ailleurs. */
  agentsVersion: number;
  onOpenSettings: () => void;
  /** Affiche le terminal d'une session (chat : terminal de l'orchestrateur). */
  onOpenTerminal: (sessionId: number) => void;
}

interface DiffStats {
  filesChanged: number;
  insertions: number;
  deletions: number;
}

const NO_AGENTS: never[] = [];
const NO_AGENTS_PROFILES: never[] = [];

/** Hauteur approximative d'une carte (mini-carte et recadrage). */
const CARD_H = ROW - 28;
const LANE = 12;
const ROOT_H = 96;

interface Relation {
  key: string;
  /** `review` : le relecteur (from) relit l'auteur (to). */
  kind: PairKind | "review";
  from: number;
  to: number;
  tip: string;
}

interface AgentFlags {
  conflict: string[];
  overlap: string[];
  diverge: string[];
}

/** Fichiers en conflit, en chevauchement ou en divergence, par agent. */
function flagsByAgent(report: ConflictReport | undefined): Map<number, AgentFlags> {
  const out = new Map<number, AgentFlags>();
  const of = (id: number): AgentFlags => {
    const cur = out.get(id) ?? { conflict: [], overlap: [], diverge: [] };
    out.set(id, cur);
    return cur;
  };
  for (const p of report?.pairs ?? []) {
    for (const id of [p.agentA, p.agentB]) {
      const f = of(id);
      if (p.kind === "conflict") f.conflict.push(...p.conflicting);
      else f.overlap.push(...p.files);
    }
  }
  for (const d of report?.divergences ?? []) of(d.agentId).diverge.push(...d.files);
  return out;
}

const listFiles = (files: string[]): string => {
  const uniq = [...new Set(files)];
  return uniq.length > 4 ? `${uniq.slice(0, 4).join(", ")} (+${uniq.length - 4})` : uniq.join(", ");
};

/** Badge de conflit : conflit réel (rouge), chevauchement ou divergence (ambre). */
function ConflictBadge({ flags, base }: { flags: AgentFlags | undefined; base: string }) {
  const { t } = useTranslation();
  if (flags === undefined) return null;
  if (flags.conflict.length > 0) {
    const files = listFiles(flags.conflict);
    return (
      <span className="conflict-badge conflict-badge--conflict" title={t("conflicts.badgeConflictHint", { files })} data-testid="conflict-badge">
        <AlertTriangle size={11} aria-hidden="true" />
        {t("conflicts.badgeConflict")}
      </span>
    );
  }
  if (flags.overlap.length > 0) {
    const files = listFiles(flags.overlap);
    return (
      <span className="conflict-badge" title={t("conflicts.badgeOverlapHint", { files })} data-testid="conflict-badge">
        <GitMerge size={11} aria-hidden="true" />
        {t("conflicts.badgeOverlap")}
      </span>
    );
  }
  if (flags.diverge.length > 0) {
    const files = listFiles(flags.diverge);
    return (
      <span className="conflict-badge" title={t("conflicts.badgeDivergeHint", { files, base })} data-testid="conflict-badge">
        <GitMerge size={11} aria-hidden="true" />
        {t("conflicts.badgeDiverge")}
      </span>
    );
  }
  return null;
}

/** Courbe horizontale propre d'un point à un autre (sortie à droite, entrée à gauche). */
const curve = (x1: number, y1: number, x2: number, y2: number): string => {
  const dx = Math.max(24, (x2 - x1) / 2);
  return `M${x1} ${y1} C ${x1 + dx} ${y1}, ${x2 - dx} ${y2}, ${x2} ${y2}`;
};

/** Ligne « Claude Code · Sonnet 5.5 » : CLI, modèle réel ou, à défaut, modèle prévu. */
function ModelLine({ cli, model }: { cli: string; model: AgentModel | undefined }) {
  const { t } = useTranslation();
  return (
    <div className="node-model mono small" data-testid="node-model">
      <span className="node-model-cli">{cli}</span>
      {model?.label !== undefined && model.label !== null && (
        <>
          <span className="muted" aria-hidden="true">
            {" · "}
          </span>
          <span className="node-model-name" title={model.model ?? undefined}>
            {model.label}
          </span>
          {model.planned && (
            <span className="tag tag--planned" title={t("conflicts.modelPlannedHint")}>
              {t("conflicts.modelPlanned")}
            </span>
          )}
        </>
      )}
    </div>
  );
}

function UsageLine({ totals, failed, cliId }: { totals: Totals | undefined; failed: boolean; cliId?: string | null }) {
  const { t, i18n } = useTranslation();
  const usd = totals === undefined || totals.costPartial ? 0 : totals.costUsd;
  const share = useShares(cliId !== undefined && usd > 0 ? [{ key: "u", cliId, projectId: null, usd }] : []).get("u");
  if (totals === undefined && failed) return <span className="muted">{t("usage.loadFailed")}</span>;
  if (totals === undefined) {
    return <span className="skeleton skeleton-stat" role="status" aria-label={t("usage.loading")} />;
  }
  const n = totalTokens(totals);
  if (n === 0) return <span className="muted">{t("usage.none")}</span>;
  return (
    <>
      <span>{t("usage.tokens", { count: n, value: formatTokens(n, i18n.language) })}</span>
      <span className="muted">
        {totals.costPartial ? (
          t("usage.costUnknown")
        ) : share ? (
          <CostShare usd={totals.costUsd} share={share} />
        ) : (
          t("usage.costApprox", { value: formatUsd(totals.costUsd, i18n.language) })
        )}
      </span>
    </>
  );
}

/** Pourcentage de budget : 80 % alerte, 100 % limite atteinte. */
const budgetLevel = (pct: number): "ok" | "warn" | "high" => (pct >= 100 ? "high" : pct >= 80 ? "warn" : "ok");

interface BudgetLineProps {
  cliId: string | null;
  projectId: number;
  agentId: number;
  budget: BudgetStatus | undefined;
  liveCost: number | undefined;
  sessions: SessionInfo[];
}

/** Coût en direct (OTLP) ou des journaux, jauge de budget et marque « arrêté (budget) ». */
function BudgetLine({ agentId, cliId, projectId, budget, liveCost, sessions }: BudgetLineProps) {
  const { t, i18n } = useTranslation();
  const entry = budget?.agents.find((x) => x.agentId === agentId);
  const spent = Math.max(entry?.spentUsd ?? 0, liveCost ?? 0);
  const share = useShares(spent > 0 ? [{ key: "a", cliId, projectId, usd: spent }] : []).get("a");
  const isLive = liveCost !== undefined && liveCost >= (entry?.spentUsd ?? 0);
  const limit = budget?.agentLimitUsd ?? null;
  const own = sessions.filter((x) => x.agentId === agentId);
  const last = own[own.length - 1];
  const stopped = last !== undefined && last.status === "exited" && last.stopReason === "budget";
  if (spent <= 0 && limit === null && !stopped) return null;
  const pct = limit === null ? 0 : (spent / limit) * 100;
  const level = budgetLevel(pct);
  return (
    <div className="node-budget mono small" data-testid={`node-budget-${agentId}`}>
      <span className={isLive ? "node-live" : "muted"} title={isLive ? t("budget.liveHint") : t("budget.logsHint")}>
        {isLive && <span className="dot dot--running" aria-hidden="true" />}
        <span data-testid={`node-cost-${agentId}`}>
          <CostShare usd={spent} share={share} />
        </span>
        {isLive && <span className="tag tag--live">{t("budget.live")}</span>}
      </span>
      {limit !== null && (
        <span className={`node-budget-gauge gauge--${level}`}>
          <span
            className="node-budget-track"
            role="progressbar"
            aria-label={t("budget.gauge", { name: String(agentId) })}
            aria-valuemin={0}
            aria-valuemax={100}
            aria-valuenow={Math.min(100, Math.round(pct))}
          >
            <span className="gauge-fill" style={{ width: `${Math.min(100, pct)}%` }} />
          </span>
          <span className="node-budget-pct">{`${Math.round(pct)} % / ${formatUsd(limit, i18n.language)}`}</span>
        </span>
      )}
      {stopped && <span className="tag tag--stopped">{t("terminal.stoppedBudget")}</span>}
    </div>
  );
}

function ActivityGraph({ project, agentsVersion, onOpenSettings, onOpenTerminal }: Props) {
  const { t } = useTranslation();
  const sessions = useSessions();
  const projectId = project?.id ?? null;
  const agentsState = agentsRes.use(projectId);
  const agents = agentsState.data ?? NO_AGENTS;
  const profilesState = profilesRes.use("all");
  const profiles = profilesState.data ?? NO_AGENTS_PROFILES;
  // Colonnes : projet, orchestrateurs, agents, relecteurs (voir `graphLayout.ts`).
  const layout = useMemo(
    () => layoutGraph(agents, (a) => profiles.find((p) => p.id === a.profileId)?.role === "orchestrator"),
    [agents, profiles],
  );
  const modelState = agentModelsRes.use(projectId);
  const modelByAgent = useMemo(() => new Map((modelState.data ?? []).map((m) => [m.agentId, m])), [modelState.data]);
  useEffect(() => {
    listenModels();
  }, []);
  const agentsLoading = agentsState.data === undefined && agentsState.loading;
  const clis = clisRes.use("all").data;
  const cliNames = useMemo(() => Object.fromEntries((clis ?? []).map((c) => [c.id, c.name])), [clis]);
  const usageState = byAgentRes.use(projectId);
  const usageByAgent = useMemo(
    () => new Map((usageState.data ?? []).map((u) => [u.agentId, u])),
    [usageState.data],
  );
  const usageFailed = usageState.data === undefined && !usageState.loading && usageState.error !== "";
  const projectUsage = usageState.data === undefined ? undefined : sumTotals(usageState.data);
  const budget = budgetRes.use(projectId).data;
  const demoStatus = demoRes.use("all").data;
  const inDemo = demoStatus?.active === true && demoStatus.projectId === projectId;
  const liveList = liveRes.use("all").data;
  const liveByAgent = useMemo(() => new Map((liveList ?? []).map((l) => [l.agentId, l.costUsd])), [liveList]);
  const isolated = stationRes.use(projectId).data?.isolation === true;
  const conflictState = conflictsRes.use(projectId);
  const flags = useMemo(() => flagsByAgent(conflictState.data), [conflictState.data]);
  const [stats, setStats] = useState<Record<number, DiffStats>>({});
  const [selected, setSelected] = useState<number | null>(null);
  const [tick, setTick] = useState<number>(0);
  const [previewIds, setPreviewIds] = useState<number[]>([]);
  const previewList = previewsRes.use("all").data;
  const previews = useMemo(() => firstByAgent(previewList ?? []), [previewList]);
  const pending = useRef<Set<number>>(new Set());

  // La liste des agents a changé ailleurs : on la recharge (les données déjà connues restent affichées).
  const firstVersion = useRef<number>(agentsVersion);
  useEffect(() => {
    if (projectId === null || firstVersion.current === agentsVersion) return;
    void agentsRes.reload(projectId);
  }, [projectId, agentsVersion]);

  // Rafraîchissement à chaque changement de sessions.
  useEffect(() => {
    // Un orchestrateur MCP peut créer des agents : la liste est rechargée avec les sessions.
    const unlisten = listen("sessions-changed", () => {
      setTick((n) => n + 1);
      if (projectId !== null) void agentsRes.reload(projectId);
    });
    return () => {
      void unlisten.then((fn) => fn());
    };
  }, [projectId]);

  // La détection de conflits tourne en tâche de fond : on recharge quand elle signale un changement.
  useEffect(() => {
    if (projectId === null) return;
    const unlisten = listen<number>("conflicts-changed", (e) => {
      if (e.payload === projectId) void conflictsRes.reload(projectId);
    });
    return () => {
      void unlisten.then((fn) => fn());
    };
  }, [projectId]);

  const resume = useResume(projectId, agents);
  const trust = useTrust();
  // Palette de commandes et mission control.
  useIntent("resumeAll", projectId, () => void resume.all());
  useIntent("diff", projectId, (i) => setSelected(i.agentId));
  const anyRunning = agents.some((a) => visualStatus(a.id, sessions) === "running");

  // Toutes les 5 s tant qu'une session d'agent tourne.
  useEffect(() => {
    if (!anyRunning) return;
    const id = window.setInterval(() => setTick((n) => n + 1), 5000);
    return () => window.clearInterval(id);
  }, [anyRunning]);

  // Une seule requête de stats en vol par agent : un tick pendant un calcul lent est ignoré.
  useEffect(() => {
    let disposed = false;
    for (const a of agents) {
      if (pending.current.has(a.id)) continue;
      pending.current.add(a.id);
      invoke<DiffStats>("agent_diff_stats", { agentId: a.id })
        .then((s) => {
          if (!disposed) setStats((cur) => ({ ...cur, [a.id]: s }));
        })
        .catch(() => undefined)
        .finally(() => pending.current.delete(a.id));
    }
    return () => {
      disposed = true;
    };
  }, [agents, tick]);

  const base = agents[0]?.baseBranch ?? "";
  const selectedAgent = agents.find((a) => a.id === selected) ?? null;
  const previewTargets: PreviewTarget[] = previewIds.flatMap((id) => {
    const a = agents.find((x) => x.id === id);
    return a === undefined ? [] : [{ agentId: id, name: a.name, url: previews.get(id)?.url ?? null }];
  });
  const projectPreviews = agents.filter((a) => previews.has(a.id));
  const togglePreview = (id: number) =>
    setPreviewIds((cur) => (cur.includes(id) ? cur.filter((x) => x !== id) : [id]));
  const comparePreviews = () => setPreviewIds(projectPreviews.slice(0, 2).map((a) => a.id));
  const runningCount = agents.filter((a) => visualStatus(a.id, sessions) === "running").length;

  if (project === null) {
    return (
      <section className="activity">
        <div className="empty empty--big">
          <Activity size={36} aria-hidden="true" />
          <strong>{t("activity.noProject")}</strong>
          <p className="muted">{t("activity.noProjectHint")}</p>
        </div>
      </section>
    );
  }

  const nameOf = (id: number): string => agents.find((x) => x.id === id)?.name ?? `#${id}`;
  const posOf = new Map(layout.nodes.map((n) => [n.agent.id, n]));
  const relations: Relation[] = [];
  for (const p of conflictState.data?.pairs ?? []) {
    const files = listFiles(p.kind === "conflict" ? p.conflicting : p.files);
    const key = p.kind === "conflict" ? "conflicts.edgeConflict" : p.kind === "clean" ? "conflicts.edgeClean" : "conflicts.edgeUnknown";
    relations.push({
      key: `${p.agentA}-${p.agentB}`,
      kind: p.kind,
      from: p.agentA,
      to: p.agentB,
      tip: t(key, { a: nameOf(p.agentA), b: nameOf(p.agentB), files }),
    });
  }
  // Auteur vers relecteur : la flèche « relit » part de l'auteur.
  for (const a of agents) {
    if (a.reviewOf === null) continue;
    relations.push({
      key: `review-${a.id}`,
      kind: "review",
      from: a.reviewOf,
      to: a.id,
      tip: t("conflicts.edgeReview", { reviewer: a.name, author: nameOf(a.reviewOf) }),
    });
  }
  interface DrawnEdge {
    r: Relation;
    d: string;
    label: { x: number; y: number } | null;
  }
  const crossEdges: DrawnEdge[] = [];
  relations.forEach((r, lane) => {
    const A = posOf.get(r.from);
    const B = posOf.get(r.to);
    if (A === undefined || B === undefined || A === B) return;
    if (r.kind === "review") {
      const x1 = A.x + A.w;
      const x2 = B.x - 3;
      crossEdges.push({ r, d: curve(x1, A.y, x2, B.y), label: { x: (x1 + x2) / 2, y: (A.y + B.y) / 2 - 8 } });
      return;
    }
    // Conflit ou chevauchement : boucle propre à droite des deux cartes.
    const xa = A.x + A.w;
    const xb = B.x + B.w;
    const bx = Math.max(xa, xb) + 18 + (lane % 4) * LANE;
    const ya = A.y - 10;
    const yb = B.y - 10;
    const dir = yb > ya ? 1 : -1;
    const d = `M${xa} ${ya} H ${bx - 8} Q ${bx} ${ya} ${bx} ${ya + dir * 8} V ${yb - dir * 8} Q ${bx} ${yb} ${bx - 8} ${yb} H ${xb}`;
    crossEdges.push({ r, d, label: null });
  });
  const colLabels: Record<string, string> = {
    project: t("graph.colProject"),
    orchestrator: t("graph.colOrchestrators"),
    agent: t("graph.colAgents"),
    reviewer: t("graph.colReviewers"),
  };
  const rects: MiniRect[] = [
    { id: "root", x: layout.root.x, y: layout.root.y - ROOT_H / 2, w: layout.root.w, h: ROOT_H },
    ...layout.nodes.map((n) => ({ id: n.agent.id, x: n.x, y: n.y - CARD_H / 2, w: n.w, h: CARD_H })),
  ];
  const profileOf = (a: Agent) => profiles.find((p) => p.id === a.profileId);

  const autonomy = stationRes.use(project.id).data?.autonomy;
  const renderCard = (n: LNode) => {
    const a = n.agent;
    const status = visualStatus(a.id, sessions, a.sessionState);
    const label = t(`agents.status.${status}`);
    const s = stats[a.id];
    const role = profileOf(a)?.role;
    const chief = n.level === "orchestrator";
    const waiting = a.reviewState === "waiting";
    const cancelled = a.reviewState === "cancelled";
    const cliName =
      a.cliId === null ? t("activity.shell") : a.cliId === DEMO_CLI ? t("demo.cliName") : (cliNames[a.cliId] ?? a.cliId);
    const authorName = a.reviewOf === null ? "" : nameOf(a.reviewOf);
    const trustSession: SessionInfo | undefined = sessions.filter((x) => x.agentId === a.id && x.status === "running" && x.trustPending)[0];
    const classes = ["node", "node--agent", `node--${status}`];
    if (chief) classes.push("node--chief");
    if (waiting) classes.push("node--waiting");
    if (cancelled) classes.push("node--cancelled");
    return (
      <div
        key={a.id}
        className={`gnode${chief ? " gnode--chief" : ""}`}
        style={{ left: n.x, top: n.y - ROW / 2, width: n.w, height: ROW }}
        data-level={n.level}
        data-agent-id={a.id}
        data-testid={`gnode-${a.id}`}
      >
        <div className="node-wrap">
          <button
            type="button"
            className={classes.join(" ")}
            aria-label={t("activity.openDiff", { name: a.name })}
            aria-pressed={selected === a.id}
            onClick={() => setSelected(selected === a.id ? null : a.id)}
          >
            <div className="node-top">
              {chief && (
                <span className="chief-icon" aria-hidden="true">
                  <RoleIcon role="orchestrator" size={18} />
                </span>
              )}
              {waiting ? (
                <Hourglass size={14} className="node-state-icon" aria-label={t("conflicts.waitingTag")} />
              ) : cancelled ? (
                <Ban size={14} className="node-state-icon node-state-icon--cancelled" aria-label={t("conflicts.cancelledTag")} />
              ) : (
                <StatusDot status={status} label={label} />
              )}
              <strong className="node-name">{a.name}</strong>
              {role !== undefined && !chief && <RoleBadge role={role} />}
              {a.tier !== null && <TierBadge tier={a.tier} />}
              {a.cliId !== null && a.cliId !== DEMO_CLI && autonomy !== undefined && <AutonomyBadge autonomy={autonomy} />}
              {trustSession !== undefined && (
                <span className="tag tag--waiting" title={t("trust.hint")} data-testid="trust-tag" data-agent={a.id}>
                  <ShieldQuestion size={11} aria-hidden="true" /> {t("trust.tag")}
                </span>
              )}
              {waiting && (
                <span className="tag tag--waiting" data-testid="review-waiting">
                  {t("conflicts.waitingTag")}
                </span>
              )}
              {cancelled && (
                <span className="tag tag--cancelled" data-testid="review-cancelled">
                  {t("conflicts.cancelledTag")}
                </span>
              )}
              {a.reviewOf !== null && !waiting && !cancelled && (
                <span className="conflict-badge conflict-badge--review" title={t("conflicts.edgeReview", { reviewer: a.name, author: authorName })}>
                  <ScanSearch size={11} aria-hidden="true" />
                  {t("conflicts.reviewTag")}
                </span>
              )}
              <ConflictBadge flags={flags.get(a.id)} base={a.baseBranch} />
              <WasteBadge projectId={a.projectId} agentId={a.id} />
              {a.parentAgentId !== null && (
                <span className="tag" title={t("mcp.child", { name: nameOf(a.parentAgentId) })}>
                  MCP
                </span>
              )}
            </div>
            <ModelLine cli={cliName} model={modelByAgent.get(a.id)} />
            {waiting || cancelled ? (
              <div className={`node-wait${cancelled ? " node-wait--cancelled" : ""}`} data-testid="review-state" title={waiting ? t("conflicts.waitingHint", { name: authorName }) : t("conflicts.cancelledHint", { name: authorName })}>
                {waiting ? <Hourglass size={13} aria-hidden="true" /> : <Ban size={13} aria-hidden="true" />}
                <span>{waiting ? t("conflicts.waitingFor", { name: authorName }) : t("conflicts.cancelledTag")}</span>
              </div>
            ) : (
              <>
                <div className="mono small muted node-branch">
                  <GitBranch size={11} aria-hidden="true" /> {a.branch}
                </div>
                <div className="node-stats mono small">
                  {s === undefined ? (
                    <span className="skeleton skeleton-stat" role="status" aria-label={t("activity.statsLoading")} />
                  ) : (
                    <>
                      <span className="add">+{s.insertions}</span> <span className="del">−{s.deletions}</span>{" "}
                      <span className="muted">{t("activity.files", { count: s.filesChanged })}</span>
                    </>
                  )}
                </div>
                {inDemo ? (
                  <DemoCostLine cost={demoStatus?.agents.find((c) => c.agentId === a.id)} />
                ) : (
                  <>
                    <div className="node-usage mono small">
                      <UsageLine
                        totals={usageState.data === undefined ? undefined : (usageByAgent.get(a.id) ?? sumTotals([]))}
                        failed={usageFailed}
                        cliId={a.cliId}
                      />
                    </div>
                    <BudgetLine agentId={a.id} cliId={a.cliId} projectId={project.id} budget={budget} liveCost={liveByAgent.get(a.id)} sessions={sessions} />
                  </>
                )}
              </>
            )}
          </button>
          {status === "interrupted" && a.reviewState === null && (
            <button
              type="button"
              className="btn btn--sm btn--primary node-resume"
              title={a.resumeNative ? t("resume.nativeHint") : t("resume.fallbackHint")}
              data-testid="resume-one"
              data-agent={a.id}
              disabled={resume.busy}
              onClick={() => void resume.one(a)}
            >
              <RotateCcw size={13} aria-hidden="true" /> {t("resume.one")}
              {!a.resumeNative && <span className="tag">{t("resume.fallbackTag")}</span>}
            </button>
          )}
          {trustSession !== undefined && (
            <button
              type="button"
              className="btn btn--sm btn--primary node-resume"
              title={t("trust.hint")}
              data-testid="trust-accept"
              data-agent={a.id}
              disabled={trust.busy}
              onClick={() => void trust.accept(a.projectId, trustSession.sessionId)}
            >
              <ShieldCheck size={13} aria-hidden="true" /> {t("trust.button")}
            </button>
          )}
          {previews.has(a.id) && (
            <button
              type="button"
              className="btn btn--sm node-preview"
              aria-pressed={previewIds.includes(a.id)}
              title={t("preview.buttonHint", { name: a.name, port: previews.get(a.id)?.port ?? 0 })}
              data-testid="preview-open"
              data-agent={a.id}
              onClick={() => togglePreview(a.id)}
            >
              <Globe size={13} aria-hidden="true" /> {t("preview.button")}
              <span className="mono"> :{previews.get(a.id)?.port}</span>
            </button>
          )}
        </div>
      </div>
    );
  };

  return (
    <div className="activity-layout">
    <ChatPanel projectId={project.id} onSelectAgent={setSelected} onOpenTerminal={onOpenTerminal} />
    <section className="activity" aria-label={t("activity.title")}>
      <header className="activity-head">
        <div>
          <h1 className="activity-title">{project.name}</h1>
          <p className="mono muted small">{project.path}</p>
        </div>
        {projectPreviews.length >= 2 && (
          <button
            type="button"
            className="btn btn--sm"
            title={t("preview.compareHint")}
            data-testid="preview-compare"
            onClick={comparePreviews}
          >
            <Columns2 size={14} aria-hidden="true" /> {t("preview.compare")}
          </button>
        )}
        <div className="legend" aria-label={t("activity.legend")}>
          {(["running", "ok", "failed", "none"] as const).map((s) => (
            <span key={s} className="legend-item" title={t(`agents.status.${s}`)}>
              <StatusDot status={s} label={t(`agents.status.${s}`)} />
              {s === "running" && runningCount > 0 && <span className="mono">{runningCount}</span>}
            </span>
          ))}
        </div>
      </header>
      <AutonomyBar projectId={project.id} />
      <ResumeBanner resume={resume} />
      {agentsState.data === undefined && !agentsState.loading && agentsState.error !== "" && (
        <p role="alert" className="alert">{`${t("agents.loadFailed")} : ${agentsState.error}`}</p>
      )}
      <div className="graph-wrap">
        <GraphCanvas
          storageKey={`psas.graph.${project.id}`}
          width={layout.width}
          height={layout.height}
          ready={!agentsLoading && !profilesState.loading}
          rects={rects}
          label={t("graph.canvas")}
        >
          {agents.length > 0 &&
            layout.cols.map((c) => (
              <span key={c.key} className="gcol-label" style={{ left: c.x, width: c.w }}>
                {colLabels[c.key]}
              </span>
            ))}
          <svg className="gedges" width={layout.width} height={layout.height} aria-hidden="true" data-testid="tree-edges">
            {layout.tree.map((e) => {
              const parent = e.from === null ? null : posOf.get(e.from);
              const child = posOf.get(e.to);
              if (child === undefined || parent === undefined) return null;
              const x1 = parent === null ? layout.root.x + layout.root.w : parent.x + parent.w;
              const y1 = parent === null ? layout.root.y : parent.y;
              return (
                <path
                  key={e.to}
                  className={`edge edge--${visualStatus(e.to, sessions, posOf.get(e.to)?.agent.sessionState)}`}
                  data-parent={e.from ?? "root"}
                  data-child={e.to}
                  d={curve(x1, y1, child.x, child.y)}
                />
              );
            })}
          </svg>
          {crossEdges.length > 0 && (
            <svg
              className="gedges gedges--cross"
              width={layout.width}
              height={layout.height}
              role="group"
              aria-label={t("conflicts.edges")}
              data-testid="cross-edges"
            >
              <defs>
                <marker id="arrow-review" viewBox="0 0 8 8" refX="7" refY="4" markerWidth="7" markerHeight="7" orient="auto">
                  <path d="M0 0 L8 4 L0 8 z" className="edge-arrow" />
                </marker>
              </defs>
              {crossEdges.map(({ r, d, label }) => (
                <g
                  key={r.key}
                  className={`xedge xedge--${r.kind}${r.kind === "review" && posOf.get(r.to)?.agent.reviewState !== null ? ` xedge--${posOf.get(r.to)?.agent.reviewState}` : ""}`}
                  data-kind={r.kind}
                  data-from={r.from}
                  data-to={r.to}
                >
                  <path className="xedge-line" d={d} markerEnd={r.kind === "review" ? "url(#arrow-review)" : undefined} />
                  <path className="xedge-hit" d={d}>
                    <title>{r.tip}</title>
                  </path>
                  {label !== null && (
                    <text className="xedge-label" x={label.x} y={label.y} textAnchor="middle" data-testid="review-label">
                      {t("conflicts.reviewArrow")}
                    </text>
                  )}
                </g>
              ))}
            </svg>
          )}
          <div
            className="gnode"
            style={{ left: layout.root.x, top: layout.root.y - ROOT_H / 2, width: layout.root.w, height: ROOT_H }}
            data-testid="gnode-root"
          >
            <div className="node node--root">
              <FolderGit2 size={16} aria-hidden="true" />
              <div>
                <strong>{project.name}</strong>
                {isolated && (
                  <span className="tag station-tag" title={t("station.badgeHint")}>
                    {t("station.badge")}
                  </span>
                )}
                {base !== "" && (
                  <div className="mono small muted">
                    <GitBranch size={11} aria-hidden="true" /> {base}
                  </div>
                )}
                {inDemo ? (
                  <DemoCostLine
                    cost={{
                      agentId: 0,
                      model: "",
                      tokens: (demoStatus?.agents ?? []).reduce((n, c) => n + c.tokens, 0),
                      costUsd: (demoStatus?.agents ?? []).reduce((n, c) => n + c.costUsd, 0),
                    }}
                  />
                ) : (
                  <div className="node-usage mono small" title={t("usage.projectTotal")}>
                    <UsageLine totals={projectUsage} failed={usageFailed} />
                  </div>
                )}
              </div>
            </div>
          </div>
          {layout.nodes.map(renderCard)}
        </GraphCanvas>
        {agentsLoading ? (
          <div className="graph-overlay skeleton-list nodes-skeleton" role="status" aria-label={t("agents.loading")}>
            <span className="skeleton skeleton-node" />
            <span className="skeleton skeleton-node" />
          </div>
        ) : agents.length === 0 ? (
          <div className="graph-overlay empty empty--inline">
            <GitBranch size={20} aria-hidden="true" />
            <strong>{t("activity.empty")}</strong>
            <p className="muted small">{t("activity.emptyHint")}</p>
          </div>
        ) : null}
      </div>
      <StationPanel projectId={project.id} />
      <BestOfPanel projectId={project.id} />
      <ProjectTypePanel projectId={project.id} />
      <RulesPanel projectId={project.id} />
      <AuditPanel projectId={project.id} />
      <TaskGraphPanel projectId={project.id} />
      <NightPanel projectId={project.id} />
      <UsagePanel projectId={project.id} projectName={project.name} onOpenSettings={onOpenSettings} />
      {previewTargets.length > 0 && (
        <PreviewPanel
          targets={previewTargets}
          withDiff={selectedAgent !== null}
          onRemove={(id) => setPreviewIds((cur) => cur.filter((x) => x !== id))}
        />
      )}
      {selectedAgent !== null && (
        <DiffView
          key={selectedAgent.id}
          agentId={selectedAgent.id}
          agentName={selectedAgent.name}
          cliId={selectedAgent.cliId}
          isReviewer={selectedAgent.reviewOf !== null}
          refreshKey={tick}
          onClose={() => setSelected(null)}
        />
      )}
    </section>
    </div>
  );
}

export default ActivityGraph;
