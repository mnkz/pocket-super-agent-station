import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useTranslation } from "react-i18next";
import { Plus, Terminal as TerminalIcon, Activity, AlertTriangle, Ban, Columns2, FolderGit2, GitBranch, GitMerge, Globe, Hourglass, RotateCcw, ScanSearch, ShieldQuestion } from "lucide-react";
import { agentsRes, clisRes, type Agent } from "../hooks/data";
import { byAgentRes, sumTotals, totalTokens, type Totals } from "../hooks/usage";
import { formatDuration, formatTokens, formatUsd } from "../format";
import { useShares, useTodayShare } from "../hooks/share";
import CostShare, { TodayCost } from "./CostShare";
import ProjectSettings, { type ProjectSection } from "./ProjectSettings";
import RecipesSection from "./RecipesSection";
import { useAdvanced } from "../hooks/advanced";
import WasteBadge from "./WasteBadge";
import { AutonomyBadge } from "./AutonomyBar";
import TaskGraphPanel, { useTaskPlan } from "./TaskGraphPanel";
import PlanNodes from "./PlanNodes";
import { layoutPlan } from "./planLayout";
import RequestResult from "./RequestResult";
import { presetsRes, stationRes } from "../hooks/station";
import { useSessions } from "../hooks/useSessions";
import { useIntent } from "../hooks/intents";
import { useNav, type OpenAgent } from "../hooks/nav";

type OpenAgentHere = (agentId: Parameters<OpenAgent>[1], opts?: Parameters<OpenAgent>[2]) => void;
import { openUrl } from "@tauri-apps/plugin-opener";
import { ctxProps } from "./ContextMenu";
import { agentMenu, copyAction } from "../hooks/ctxActions";
import { askDiscard, useKeptIds } from "../hooks/closeRequest";
import CloseReportCard from "./CloseReportCard";
import AgentSpace, { type AgentTab } from "./AgentSpace";
import type { PreviewTarget } from "./PreviewPanel";
import { firstByAgent, previewsRes } from "../hooks/preview";
import { profilesRes } from "../hooks/profiles";
import RoleBadge, { RoleIcon } from "./RoleBadge";
import GraphCanvas, { type MiniRect } from "./GraphCanvas";
import { COL_GAP, edgePath, LABEL_H, layoutGraph, PAD, type Heights, type LNode, type LTerm } from "./graphLayout";
import HistoryView from "./HistoryView";
import ProjectTabs, { type ProjectTab } from "./ProjectTabs";
import ChatPanel from "./ChatPanel";
import StationInfo from "./StationInfo";
import { stationName, stationRowsRes } from "../hooks/stationRows";
import { fetchTerminals, type ProjectTerminal } from "../hooks/history";
import { useToast } from "../hooks/useToast";
import { errMsg } from "../hooks/resource";
import { agentModelsRes, listenModels, type AgentModel } from "../hooks/models";
import TierBadge from "./TierBadge";
import StatusDot, { visualStatus } from "./StatusDot";
import SpecPanel from "./SpecPanel";
import { DemoCostLine } from "./DemoBar";
import { DEMO_CLI, demoRes } from "../hooks/demo";
import { useResume } from "../hooks/resume";
import DecisionCards from "./DecisionCards";
import type { DecisionFocus } from "../hooks/decisions";
import { budgetRes, liveRes, type BudgetStatus } from "../hooks/live";
import { conflictsRes, type ConflictReport, type PairKind } from "../hooks/conflicts";
import type { SessionInfo } from "../hooks/useSessions";

interface Props {
  project: { id: number; name: string; path: string } | null;
  /** Incrémenté quand la liste des agents change ailleurs. */
  agentsVersion: number;
  onOpenSettings: () => void;
  /** Onglet du projet affiché (choisi dans la barre d'onglets de l'application). */
  tab: ProjectTab;
  onTab: (tab: ProjectTab) => void;
  /** Section ouverte dans l'onglet Réglages. */
  section: ProjectSection;
  onSection: (section: ProjectSection) => void;
  /** Affiche le terminal d'une session (chat : terminal de l'orchestrateur). */
  onOpenTerminal: (sessionId: number) => void;
  /** Station ouverte (état de navigation) : son espace s'affiche quand aucun agent n'est ouvert. */
  stationId: number | null;
  /** Agent dont le tiroir est ouvert et son onglet (état de navigation). */
  agentId: number | null;
  drawerTab: AgentTab;
  /** Ouvre le tiroir d'un agent (null : le ferme). */
  onDrawer: (agentId: number | null, tab?: AgentTab) => void;
  /** Reçoit l'emplacement du terminal dans le tiroir. */
  onTermSlot: (el: HTMLElement | null) => void;
  /** Décision à mettre en avant (notification, cloche). */
  decisionFocus: DecisionFocus | null;
}

interface DiffStats {
  filesChanged: number;
  insertions: number;
  deletions: number;
}

const NO_AGENTS: never[] = [];
const NO_AGENTS_PROFILES: never[] = [];

const LANE = 12;
/** Largeur du message « aucun agent », à droite du nœud projet. */
const EMPTY_W = 320;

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

interface UsageLineProps {
  totals: Totals | undefined;
  failed: boolean;
  cliId?: string | null;
  projectId?: number | null;
  /** Dépense connue d'ailleurs (coût en direct, budget) : la plus haute l'emporte. */
  extraUsd?: number;
  testId?: string;
}

/** Une seule ligne : tokens, puis part du quota en premier et `$` en secondaire. */
function UsageLine({ totals, failed, cliId, projectId = null, extraUsd = 0, testId }: UsageLineProps) {
  const { t, i18n } = useTranslation();
  const logged = totals === undefined || totals.costPartial ? 0 : totals.costUsd;
  const usd = Math.max(logged, extraUsd);
  const share = useShares(cliId !== undefined && usd > 0 ? [{ key: "u", cliId, projectId, usd }] : []).get("u");
  if (totals === undefined && failed) return <span className="muted">{t("usage.loadFailed")}</span>;
  if (totals === undefined) {
    return <span className="skeleton skeleton-stat" role="status" aria-label={t("usage.loading")} />;
  }
  const n = totalTokens(totals);
  if (n === 0 && usd <= 0) return <span className="muted">{t("usage.none")}</span>;
  return (
    <>
      {n > 0 && <span>{t("usage.tokens", { count: n, value: formatTokens(n, i18n.language) })}</span>}
      <span className="muted">
        {totals.costPartial && usd <= 0 ? (
          t("usage.costUnknown")
        ) : (
          <CostShare usd={usd} share={share} testId={testId} />
        )}
      </span>
    </>
  );
}

/** Part de quota et `$` du projet entier (jour courant), sans doublon. */
function ProjectUsage({ projectId, totals, failed }: { projectId: number; totals: Totals | undefined; failed: boolean }) {
  const { t, i18n } = useTranslation();
  const today = useTodayShare(projectId);
  if (totals === undefined && failed) return <span className="muted">{t("usage.loadFailed")}</span>;
  if (totals === undefined) return <span className="skeleton skeleton-stat" role="status" aria-label={t("usage.loading")} />;
  const n = totalTokens(totals);
  if (n === 0) return <span className="muted">{t("usage.none")}</span>;
  return (
    <>
      <span>{t("usage.tokens", { count: n, value: formatTokens(n, i18n.language) })}</span>
      <span className="muted">{totals.costPartial ? t("usage.costUnknown") : <TodayCost usd={totals.costUsd} today={today} />}</span>
    </>
  );
}

/** Pourcentage de budget : 80 % alerte, 100 % limite atteinte. */
const budgetLevel = (pct: number): "ok" | "warn" | "high" => (pct >= 100 ? "high" : pct >= 80 ? "warn" : "ok");

interface BudgetLineProps {
  agentId: number;
  spent: number;
  isLive: boolean;
  budget: BudgetStatus | undefined;
  sessions: SessionInfo[];
}

/** Jauge de budget, marque « direct » et « arrêté (budget) » ; le coût est dans la ligne d'usage. */
function BudgetLine({ agentId, spent, isLive, budget, sessions }: BudgetLineProps) {
  const { t, i18n } = useTranslation();
  const limit = budget?.agentLimitUsd ?? null;
  const own = sessions.filter((x) => x.agentId === agentId);
  const last = own[own.length - 1];
  const stopped = last !== undefined && last.status === "exited" && last.stopReason === "budget";
  if (!isLive && limit === null && !stopped) return null;
  const pct = limit === null ? 0 : (spent / limit) * 100;
  const level = budgetLevel(pct);
  return (
    <div className="node-budget mono small" data-testid={`node-budget-${agentId}`}>
      {isLive && (
        <span className="node-live" title={t("budget.liveHint")}>
          <span className="dot dot--running" aria-hidden="true" />
          <span className="tag tag--live">{t("budget.live")}</span>
        </span>
      )}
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

function ActivityGraph({ project, agentsVersion, onOpenSettings, onOpenTerminal, tab, onTab, section, onSection, stationId, agentId, drawerTab, onDrawer, onTermSlot, decisionFocus }: Props) {
  const advanced = useAdvanced();
  const { t, i18n } = useTranslation();
  const sessions = useSessions();
  const projectId = project?.id ?? null;
  const nav = useNav();
  const openAgent: OpenAgentHere = (id, opts) => {
    if (projectId !== null) nav.openAgent(projectId, id, opts);
  };
  /** Terminal choisi : il s'affiche dans l'onglet Terminal de l'espace agent (celui de son agent, sinon l'orchestrateur). */
  // Terminal choisi : le chat montre le fil de son agent (jusqu'à la prochaine sélection dans le graphe).
  const [termAgentId, setTermAgentId] = useState<number | null>(null);
  const stationRows = stationRowsRes.use(project?.id ?? null).data;
  const presets = presetsRes.use(0).data;
  const showSession = (sessionId: number) => {
    setTermAgentId(sessions.find((s) => s.sessionId === sessionId)?.agentId ?? null);
    onDrawer(sessions.find((s) => s.sessionId === sessionId)?.agentId ?? null, "terminal");
    onOpenTerminal(sessionId);
  };
  const agentsState = agentsRes.use(projectId);
  const keptIds = useKeptIds(projectId);
  const agents = agentsState.data ?? NO_AGENTS;
  const profilesState = profilesRes.use("all");
  const profiles = profilesState.data ?? NO_AGENTS_PROFILES;
  // Colonnes : projet, orchestrateurs, agents, relecteurs (voir `graphLayout.ts`).
  const [heights, setHeights] = useState<Heights>(new Map());
  const toast = useToast();
  const [terminals, setTerminals] = useState<ProjectTerminal[]>([]);
  const [now, setNow] = useState<number>(() => Date.now());
  const selected = agentId;
  // Agents terminés (ok ou échec) : cartes compactes, rangées après les agents en cours.
  const finished = useMemo(() => {
    const ids = new Set<number>();
    for (const a of agents) {
      const st = visualStatus(a.id, sessions, a.sessionState, a.sessionExit);
      if ((st === "ok" || st === "failed") && a.reviewState !== "waiting" && a.reviewState !== "cancelled") ids.add(a.id);
    }
    return ids;
  }, [agents, sessions]);
  const layout = useMemo(
    () =>
      layoutGraph(
        agents,
        (a) => profiles.find((p) => p.id === a.profileId)?.role === "orchestrator",
        heights,
        terminals.map((x) => x.sessionId),
        finished,
      ),
    [agents, profiles, heights, terminals, finished],
  );
  // Terminaux hors agents : liste, port et dernière ligne fournis par Rust ; relevé périodique tant qu'un tourne.
  const termsRunning = terminals.some((x) => x.status === "running");
  useEffect(() => {
    if (projectId === null) return;
    let off = false;
    const load = () => {
      fetchTerminals(projectId)
        .then((v) => {
          if (!off) {
            setTerminals(v);
            setNow(Date.now());
          }
        })
        .catch(() => undefined);
    };
    load();
    const un = listen("sessions-changed", load);
    const id = termsRunning ? window.setInterval(load, 3000) : undefined;
    return () => {
      off = true;
      if (id !== undefined) window.clearInterval(id);
      void un.then((f) => f());
    };
  }, [projectId, termsRunning]);
  const openShell = async () => {
    if (projectId === null) return;
    try {
      showSession(await invoke<number>("spawn_terminal", { projectId, cliId: null, agentId: null, cols: 80, rows: 24 }));
    } catch (e) {
      toast.error(`${t("terminals.addFailed")} : ${errMsg(e)}`);
    }
  };
  // Hauteur réelle des cartes, mesurée après rendu : le placement vertical s'y adapte.
  const observer = useRef<ResizeObserver | null>(null);
  const watched = useRef(new Map<Element, number | "root">());
  const els = useRef(new Map<number | "root", HTMLElement>());
  useEffect(() => {
    const ro = new ResizeObserver((entries) => {
      setHeights((cur) => {
        let next: Map<number | "root", number> | null = null;
        for (const e of entries) {
          const id = watched.current.get(e.target);
          const h = e.target instanceof HTMLElement ? Math.ceil(e.target.offsetHeight) : 0;
          if (id === undefined || h <= 0 || cur.get(id) === h) continue;
          next ??= new Map(cur);
          next.set(id, h);
        }
        return next ?? cur;
      });
    });
    observer.current = ro;
    for (const el of watched.current.keys()) ro.observe(el);
    return () => ro.disconnect();
  }, []);
  const measureRef = useCallback(
    (id: number | "root") => (el: HTMLElement | null) => {
      const prev = els.current.get(id);
      if (prev === el || (el === null && prev === undefined)) return;
      if (prev !== undefined) {
        observer.current?.unobserve(prev);
        watched.current.delete(prev);
        els.current.delete(id);
      }
      if (el !== null) {
        els.current.set(id, el);
        watched.current.set(el, id);
        observer.current?.observe(el);
      }
    },
    [],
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
  const [tick, setTick] = useState<number>(0);
  // Deux agents comparés côte à côte dans l'onglet Aperçu du tiroir.
  const [compareIds, setCompareIds] = useState<number[]>([]);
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

  const resume = useResume(projectId, agents);
  // Palette de commandes et mission control.
  useIntent("resumeAll", projectId, () => void resume.all());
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

  // L'agent du tiroir n'existe plus (supprimé, autre projet) : le tiroir se ferme.
  const drawerGone = agentsState.data !== undefined && selected !== null && !agents.some((x) => x.id === selected);
  useEffect(() => {
    if (drawerGone) onDrawer(null);
  }, [drawerGone, onDrawer]);

  const base = agents[0]?.baseBranch ?? "";
  const selectedAgent = agents.find((a) => a.id === selected) ?? null;
  const comparing = selected !== null && compareIds.length > 1 && compareIds.includes(selected);
  const previewTargets: PreviewTarget[] = (comparing ? compareIds : selected === null ? [] : [selected]).flatMap((id) => {
    const a = agents.find((x) => x.id === id);
    return a === undefined ? [] : [{ agentId: id, name: a.name, url: previews.get(id)?.url ?? null }];
  });
  const projectPreviews = agents.filter((a) => previews.has(a.id));
  /** Session de l'agent : la plus récente en cours, sinon la dernière. */
  const sessionOf = (id: number): number | undefined => {
    const own = sessions.filter((x) => x.agentId === id);
    const running = own.filter((x) => x.status === "running");
    return (running[running.length - 1] ?? own[own.length - 1])?.sessionId;
  };
  const openDrawer = (id: number, tab: AgentTab) => {
    setCompareIds([]);
    openAgent(id, { tab });
    if (tab === "terminal") {
      const sid = sessionOf(id);
      if (sid !== undefined) onOpenTerminal(sid);
    }
  };
  const plan = useTaskPlan(projectId ?? 0, (id) => openDrawer(id, drawerTab));
  const comparePreviews = () => {
    const ids = projectPreviews.slice(0, 2).map((a) => a.id);
    setCompareIds(ids);
    if (ids[0] !== undefined) openAgent(ids[0], { tab: "preview" });
  };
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

  const measured = heights.has("root") && agents.every((a) => heights.has(a.id)) && terminals.every((x) => heights.has(-x.sessionId));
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
      if (A.x === B.x) {
        // Relecteur sous son auteur, dans la même colonne : lien vertical court.
        const vx = A.x + 20;
        crossEdges.push({ r, d: `M${vx} ${A.y + A.h} V ${B.y - 3}`, label: null });
        return;
      }
      crossEdges.push({ r, d: edgePath(x1, A.cy, x2, B.cy), label: { x: x2 - 36, y: B.cy - 8 } });
      return;
    }
    // Conflit ou chevauchement : boucle propre à droite des deux cartes.
    const xa = A.x + A.w;
    const xb = B.x + B.w;
    const bx = Math.max(xa, xb) + 18 + (lane % 4) * LANE;
    const ya = A.cy - 10;
    const yb = B.cy - 10;
    const dir = yb > ya ? 1 : -1;
    const d = `M${xa} ${ya} H ${bx - 8} Q ${bx} ${ya} ${bx} ${ya + dir * 8} V ${yb - dir * 8} Q ${bx} ${yb} ${bx - 8} ${yb} H ${xb}`;
    crossEdges.push({ r, d, label: null });
  });
  const colLabels: Record<string, string> = {
    project: t("graph.colProject"),
    orchestrator: t("graph.colOrchestrators"),
    agent: t("graph.colAgents"),
    reviewer: t("graph.colReviewers"),
    terminal: t("graph.colTerminals"),
  };
  const rects: MiniRect[] = [
    { id: "root", x: layout.root.x, y: layout.root.y, w: layout.root.w, h: layout.root.h },
    ...layout.nodes.map((n) => ({ id: n.agent.id, x: n.x, y: n.y, w: n.w, h: n.h })),
    ...layout.terms.map((n) => ({ id: -n.id, x: n.x, y: n.y, w: n.w, h: n.h })),
  ];
  // Plan de tâches : posé sous les agents, dans le même canevas.
  const planTitleY = layout.height - 8;
  const planLayout = layoutPlan(plan.tasks, PAD, planTitleY + LABEL_H);
  const hasPlan = plan.tasks.length > 0;
  if (hasPlan) {
    for (const b of planLayout.boxes) rects.push({ id: `p${b.task.id}`, x: b.x, y: b.y, w: b.w, h: b.h });
  }
  const canvasW = Math.max(layout.width + (agents.length === 0 ? EMPTY_W + COL_GAP : 0), hasPlan ? PAD + planLayout.width + PAD : 0);
  const canvasH = hasPlan ? planTitleY + LABEL_H + planLayout.height + PAD : layout.height;
  const profileOf = (a: Agent) => profiles.find((p) => p.id === a.profileId);

  const renderTerm = (n: LTerm) => {
    const x = terminals.find((v) => v.sessionId === n.id);
    if (x === undefined) return null;
    const running = x.status === "running";
    const name =
      x.kind === "shell" ? `${t("terminals.shell")} #${x.sessionId}` : `${x.cliId === null ? "" : (cliNames[x.cliId] ?? x.cliId)} #${x.sessionId}`;
    const state = running ? t("terminals.running") : t("terminals.exited", { code: x.exitCode ?? "?" });
    const dur = formatDuration(Math.max(0, (x.endedAt ?? now) - x.startedAt));
    return (
      <div
        key={`t${x.sessionId}`}
        className="gnode"
        ref={measureRef(-x.sessionId)}
        style={{ left: n.x, top: n.y, width: n.w }}
        data-testid={`gterm-${x.sessionId}`}
        {...ctxProps(() => [
          { id: "show", label: t("ctx.show"), onSelect: () => showSession(x.sessionId) },
          ...(running
            ? [{ id: "stop", label: t("ctx.stop"), onSelect: () => void invoke<void>("kill_terminal", { id: x.sessionId }).catch(() => undefined) }]
            : []),
          { id: "close", label: t("ctx.close"), onSelect: () => void invoke<void>("close_terminal", { id: x.sessionId }).catch(() => undefined) },
          ...(x.port !== null
            ? [
                { id: "open-url", label: t("ctx.open") + ` localhost:${x.port}`, onSelect: () => void openUrl(`http://localhost:${x.port}`) },
                { id: "copy-url", label: t("ctx.copyUrl"), onSelect: copyAction(t, toast, `http://localhost:${x.port}`) },
              ]
            : []),
        ])}
      >
        <button type="button" className="node node--term" title={t("terminals.hint")} onClick={() => showSession(x.sessionId)}>
          <div className="node-term-top">
            <StatusDot status={running ? "running" : x.exitCode === 0 ? "ok" : "failed"} label={state} />
            <strong title={name}>{name}</strong>
            {x.port !== null && (
              <span className="tag mono" title={t("terminals.port")} data-testid="term-port">
                {`localhost:${x.port}`}
              </span>
            )}
          </div>
          <div className="mono small muted">{`${state} · ${dur}`}</div>
          <div className="mono small node-term-line" title={x.lastLine}>
            {x.lastLine === "" ? t("terminals.noOutput") : x.lastLine}
          </div>
        </button>
      </div>
    );
  };
  const autonomy = stationRes.use(project.id).data?.autonomy;
  const renderCard = (n: LNode) => {
    const a = n.agent;
    const status = visualStatus(a.id, sessions, a.sessionState, a.sessionExit);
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
    const entry = budget?.agents.find((x) => x.agentId === a.id);
    const liveCost = liveByAgent.get(a.id);
    const spent = Math.max(entry?.spentUsd ?? 0, liveCost ?? 0);
    const isLive = liveCost !== undefined && liveCost >= (entry?.spentUsd ?? 0) && liveCost > 0;
    const classes = ["node", "node--agent", `node--${status}`];
    const compact = finished.has(a.id) && !chief && selected !== a.id;
    if (finished.has(a.id) && !chief) classes.push("node--done");
    if (compact) classes.push("node--compact");
    if (chief) classes.push("node--chief");
    if (waiting) classes.push("node--waiting");
    if (cancelled) classes.push("node--cancelled");
    return (
      <div
        key={a.id}
        className={`gnode${chief ? " gnode--chief" : ""}`}
        ref={measureRef(a.id)}
        style={{ left: n.x, top: n.y, width: n.w }}
        data-level={n.level}
        data-agent-id={a.id}
        data-testid={`gnode-${a.id}`}
        {...ctxProps(() =>
          agentMenu({
            t,
            toast,
            agent: a,
            sessions,
            lead: [
              { id: "diff", label: t("ctx.diff"), onSelect: () => openDrawer(a.id, "diff") },
              { id: "backstage", label: t("ctx.backstage"), onSelect: () => openDrawer(a.id, "backstage") },
              ...(previews.has(a.id) ? [{ id: "preview", label: t("ctx.preview"), onSelect: () => openDrawer(a.id, "preview") }] : []),
              { id: "terminal", label: t("ctx.open"), onSelect: () => openDrawer(a.id, "terminal") },
            ],
            onResume: (ag) => resume.one(ag),
            onDiscard: keptIds.has(a.id)
              ? (ag) => askDiscard(ag.id, ag.name).catch((e: unknown) => toast.error(errMsg(e)))
              : undefined,
          }),
        )}
      >
        <div className="node-wrap">
          <button
            type="button"
            className={classes.join(" ")}
            aria-label={t("activity.openDiff", { name: a.name })}
            aria-pressed={selected === a.id}
            onClick={() => {
              if (selected === a.id) onDrawer(null);
              else openDrawer(a.id, drawerTab);
            }}
          >
            {compact ? (
              <div className="node-compact-line">
                <StatusDot status={status} label={label} />
                <strong className="node-name" title={a.name}>{a.name}</strong>
                {role !== undefined && <RoleBadge role={role} />}
                {s !== undefined && (
                  <span className="mono small node-compact-diff">
                    <span className="add">+{s.insertions}</span> <span className="del">−{s.deletions}</span>
                  </span>
                )}
                {!inDemo && spent > 0 && <span className="mono small muted">{formatUsd(spent, i18n.language)}</span>}
              </div>
            ) : (
            <>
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
              <strong className="node-name" title={a.name}>{a.name}</strong>
              {role !== undefined && !chief && <RoleBadge role={role} />}
              {advanced && a.tier !== null && <TierBadge tier={a.tier} />}
              {advanced && a.cliId !== null && a.cliId !== DEMO_CLI && autonomy !== undefined && <AutonomyBadge autonomy={autonomy} />}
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
              {advanced && <ConflictBadge flags={flags.get(a.id)} base={a.baseBranch} />}
              {advanced && <WasteBadge projectId={a.projectId} agentId={a.id} />}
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
                  <GitBranch size={11} aria-hidden="true" /> <span title={a.branch}>{a.branch}</span>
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
                        projectId={project.id}
                        extraUsd={spent}
                        testId={`node-cost-${a.id}`}
                      />
                    </div>
                    <BudgetLine agentId={a.id} spent={spent} isLive={isLive} budget={budget} sessions={sessions} />
                  </>
                )}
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
          {previews.has(a.id) && (
            <button
              type="button"
              className="btn btn--sm node-preview"
              aria-pressed={selected === a.id && drawerTab === "preview"}
              title={t("preview.buttonHint", { name: a.name, port: previews.get(a.id)?.port ?? 0 })}
              data-testid="preview-open"
              data-agent={a.id}
              onClick={() => openDrawer(a.id, "preview")}
            >
              <Globe size={13} aria-hidden="true" /> {t("preview.button")}
              <span className="mono"> :{previews.get(a.id)?.port}</span>
            </button>
          )}
        </div>
      </div>
    );
  };

  const agentOpen = selectedAgent !== null || drawerTab === "terminal";
  const stationRow = (stationRows ?? []).find((x) => x.id === stationId);
  const stationTitle = stationRow === undefined ? t("stationSpace.title") : stationName(t, presets, stationRow);

  return (
    <div className="activity-layout">
    {agentOpen && (
    <AgentSpace
      key={selectedAgent?.id ?? 0}
      projectId={project.id}
      agent={selectedAgent}
      tab={drawerTab}
      onTab={(tab) => (selectedAgent === null ? onDrawer(null, tab) : openDrawer(selectedAgent.id, tab))}
      onClose={() => onDrawer(null, "chat")}
      focusAgentId={agentId ?? termAgentId}
      onSelectAgent={(id) => openAgent(id, { tab: "chat" })}
      onOpenTerminal={showSession}
      refreshKey={tick}
      previewTargets={previewTargets}
      onRemovePreview={(id) => {
        if (comparing) setCompareIds((cur) => cur.filter((x) => x !== id));
        else if (selectedAgent !== null) openAgent(selectedAgent.id, { tab: "diff" });
      }}
      resume={
        selectedAgent !== null &&
        visualStatus(selectedAgent.id, sessions, selectedAgent.sessionState, selectedAgent.sessionExit) === "interrupted" &&
        selectedAgent.reviewState === null
          ? { busy: resume.busy, fallback: !selectedAgent.resumeNative, onResume: () => void resume.one(selectedAgent) }
          : undefined
      }
      onTermSlot={onTermSlot}
    />
    )}
    {!agentOpen && (
    <section className="agent-space station-space" aria-label={t("activity.title")} data-testid="station-space">
      <header className="drawer-head">
        <h3 className="agent-space-title">
          <RoleIcon role="orchestrator" size={14} /> {stationTitle}
        </h3>
      </header>
      <ProjectTabs projectId={project.id} tab={tab} onTab={onTab} />
      <div className="drawer-pane" role="tabpanel">
      {tab === "chat" ? (
        <div className="agent-space-chat">
          <ChatPanel projectId={project.id} focusAgentId={agentId ?? termAgentId} onSelectAgent={(id) => openAgent(id, { tab: "chat" })} onOpenTerminal={showSession} embedded />
        </div>
      ) : (
      <div className="station-scroll activity">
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
        {tab === "request" && terminals.length === 0 && (
          <button type="button" className="btn btn--sm" title={t("terminals.add")} aria-label={t("terminals.add")} data-testid="term-add-head" onClick={() => void openShell()}>
            <TerminalIcon size={14} aria-hidden="true" /> <Plus size={11} aria-hidden="true" />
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
      {tab === "request" && (
        <DecisionCards
          projectId={project.id}
          resume={resume}
          onOpenTerminal={showSession}
          onOpenDiff={(id) => openAgent(id, { tab: "diff" })}
          focus={decisionFocus}
        />
      )}
      {tab === "request" && <CloseReportCard projectId={project.id} />}
      {tab === "request" && <SpecPanel projectId={project.id} />}
      {agentsState.data === undefined && !agentsState.loading && agentsState.error !== "" && (
        <p role="alert" className="alert">{`${t("agents.loadFailed")} : ${agentsState.error}`}</p>
      )}
      {tab === "history" ? (
        <HistoryView projectId={project.id} onOpenAgent={(id) => openAgent(id)} />
      ) : tab === "request" ? (
      <>
      <div className="graph-wrap">
        <GraphCanvas
          storageKey={`psas.graph.${project.id}`}
          width={canvasW}
          height={canvasH}
          ready={!agentsLoading && !profilesState.loading && measured}
          rects={rects}
          label={t("graph.canvas")}
          fitFloor={hasPlan ? 0.85 : undefined}
        >
          {(agents.length > 0 || terminals.length > 0) &&
            layout.cols.map((c) => (
              <span key={c.key} className={`gcol-label${c.key === "terminal" ? " gcol-label--term" : ""}`} style={{ left: c.x, width: c.w }}>
                {colLabels[c.key]}
                {c.key === "terminal" && (
                  <button type="button" className="gcol-add" title={t("terminals.add")} aria-label={t("terminals.add")} data-testid="term-add" onClick={() => void openShell()}>
                    <Plus size={12} aria-hidden="true" />
                  </button>
                )}
              </span>
            ))}
          <svg className="gedges" width={layout.width} height={layout.height} aria-hidden="true" data-testid="tree-edges">
            {layout.terms.map((n) => (
              <path
                key={`te${n.id}`}
                className="edge edge--term"
                data-term={n.id}
                d={edgePath(n.x + n.w, n.cy, layout.root.x, layout.root.cy)}
              />
            ))}
            {layout.tree.map((e) => {
              const parent = e.from === null ? null : posOf.get(e.from);
              const child = posOf.get(e.to);
              if (child === undefined || parent === undefined) return null;
              const x1 = parent === null ? layout.root.x + layout.root.w : parent.x + parent.w;
              const y1 = parent === null ? layout.root.cy : parent.cy;
              return (
                <path
                  key={e.to}
                  className={`edge edge--${visualStatus(e.to, sessions, posOf.get(e.to)?.agent.sessionState, posOf.get(e.to)?.agent.sessionExit)}`}
                  data-parent={e.from ?? "root"}
                  data-child={e.to}
                  d={e.path ?? edgePath(x1, y1, child.x, child.cy)}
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
            ref={measureRef("root")}
            style={{ left: layout.root.x, top: layout.root.y, width: layout.root.w }}
            data-testid="gnode-root"
          >
            <div className="node node--root">
              <FolderGit2 size={16} aria-hidden="true" />
              <div className="node-root-body">
                <div className="node-root-title">
                  <strong title={project.name}>{project.name}</strong>
                  {isolated && (
                    <span className="tag station-tag" title={t("station.badgeHint")}>
                      {t("station.badge")}
                    </span>
                  )}
                </div>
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
                    <ProjectUsage projectId={project.id} totals={projectUsage} failed={usageFailed} />
                  </div>
                )}
              </div>
            </div>
          </div>
          {layout.nodes.map(renderCard)}
          {layout.terms.map(renderTerm)}
          {hasPlan && <PlanNodes plan={plan} layout={planLayout} agents={agents} titleAt={{ x: PAD, y: planTitleY }} />}
          {agentsLoading ? (
            <div
              className="graph-empty skeleton-list nodes-skeleton"
              style={{ left: layout.root.x + layout.root.w + COL_GAP, top: layout.root.y, width: EMPTY_W }}
              role="status"
              aria-label={t("agents.loading")}
            >
              <span className="skeleton skeleton-node" />
              <span className="skeleton skeleton-node" />
            </div>
          ) : agents.length === 0 ? (
            <div
              className="graph-empty empty empty--inline"
              style={{ left: layout.root.x + layout.root.w + COL_GAP, top: layout.root.y, width: EMPTY_W, minHeight: layout.root.h }}
            >
              <GitBranch size={20} aria-hidden="true" />
              <strong>{t("activity.empty")}</strong>
              <p className="muted small">{t("activity.emptyHint")}</p>
            </div>
          ) : null}
        </GraphCanvas>
      </div>
      <RequestResult projectId={project.id} />
      <TaskGraphPanel plan={plan} />
      <RecipesSection projectId={project.id} onOpenTerminal={showSession} />
      </>
      ) : null}
      {tab === "settings" && (
        <>
          <StationInfo stationId={stationId} />
          <ProjectSettings
            projectId={project.id}
            projectName={project.name}
            section={section}
            onSection={onSection}
            onOpenSettings={onOpenSettings}
          />
        </>
      )}
      </div>
      )}
      </div>
    </section>
    )}
    </div>
  );
}

export default ActivityGraph;
