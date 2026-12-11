import { useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useTranslation } from "react-i18next";
import { Activity, FolderGit2, GitBranch } from "lucide-react";
import { agentsRes, clisRes } from "../hooks/data";
import { byAgentRes, sumTotals, totalTokens, type Totals } from "../hooks/usage";
import { formatTokens, formatUsd } from "../format";
import UsagePanel from "./UsagePanel";
import StationPanel from "./StationPanel";
import { stationRes } from "../hooks/station";
import { useSessions } from "../hooks/useSessions";
import DiffView from "./DiffView";
import { profilesRes } from "../hooks/profiles";
import RoleBadge from "./RoleBadge";
import StatusDot, { visualStatus } from "./StatusDot";

interface Props {
  project: { id: number; name: string; path: string } | null;
  /** Incrémenté quand la liste des agents change ailleurs. */
  agentsVersion: number;
  onOpenSettings: () => void;
}

interface DiffStats {
  filesChanged: number;
  insertions: number;
  deletions: number;
}

const ROW = 124;
const NO_AGENTS: never[] = [];
const NO_AGENTS_PROFILES: never[] = [];

function UsageLine({ totals, failed }: { totals: Totals | undefined; failed: boolean }) {
  const { t, i18n } = useTranslation();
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
        {totals.costPartial ? t("usage.costUnknown") : t("usage.costApprox", { value: formatUsd(totals.costUsd, i18n.language) })}
      </span>
    </>
  );
}

function ActivityGraph({ project, agentsVersion, onOpenSettings }: Props) {
  const { t } = useTranslation();
  const sessions = useSessions();
  const projectId = project?.id ?? null;
  const agentsState = agentsRes.use(projectId);
  const agents = agentsState.data ?? NO_AGENTS;
  const profiles = profilesRes.use("all").data ?? NO_AGENTS_PROFILES;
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
  const isolated = stationRes.use(projectId).data?.isolation === true;
  const [stats, setStats] = useState<Record<number, DiffStats>>({});
  const [selected, setSelected] = useState<number | null>(null);
  const [tick, setTick] = useState<number>(0);
  const pending = useRef<Set<number>>(new Set());

  // La liste des agents a changé ailleurs : on la recharge (les données déjà connues restent affichées).
  const firstVersion = useRef<number>(agentsVersion);
  useEffect(() => {
    if (projectId === null || firstVersion.current === agentsVersion) return;
    void agentsRes.reload(projectId);
  }, [projectId, agentsVersion]);

  // Rafraîchissement à chaque changement de sessions.
  useEffect(() => {
    const unlisten = listen("sessions-changed", () => setTick((n) => n + 1));
    return () => {
      void unlisten.then((fn) => fn());
    };
  }, []);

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

  const mid = (agents.length * ROW) / 2;

  return (
    <section className="activity" aria-label={t("activity.title")}>
      <header className="activity-head">
        <div>
          <h1 className="activity-title">{project.name}</h1>
          <p className="mono muted small">{project.path}</p>
        </div>
        <div className="legend" aria-label={t("activity.legend")}>
          {(["running", "ok", "failed", "none"] as const).map((s) => (
            <span key={s} className="legend-item">
              <StatusDot status={s} label={t(`agents.status.${s}`)} /> {t(`agents.status.${s}`)}
              {s === "running" && runningCount > 0 ? ` (${runningCount})` : ""}
            </span>
          ))}
        </div>
      </header>
      {agentsState.data === undefined && !agentsState.loading && agentsState.error !== "" && (
        <p role="alert" className="alert">{`${t("agents.loadFailed")} : ${agentsState.error}`}</p>
      )}
      <div className="graph" role="group" aria-label={t("activity.graph")}>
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
            <div className="node-usage mono small" title={t("usage.projectTotal")}>
              <UsageLine totals={projectUsage} failed={usageFailed} />
            </div>
          </div>
        </div>
        {agentsLoading ? (
          <div className="skeleton-list nodes-skeleton" role="status" aria-label={t("agents.loading")}>
            <span className="skeleton skeleton-node" />
            <span className="skeleton skeleton-node" />
          </div>
        ) : agents.length === 0 ? (
          <div className="empty empty--inline">
            <GitBranch size={20} aria-hidden="true" />
            <strong>{t("activity.empty")}</strong>
            <p className="muted small">{t("activity.emptyHint")}</p>
          </div>
        ) : (
          <>
            <svg width="56" height={agents.length * ROW} aria-hidden="true" className="edges">
              {agents.map((a, i) => {
                const cy = i * ROW + ROW / 2;
                return (
                  <path
                    key={a.id}
                    className={`edge edge--${visualStatus(a.id, sessions)}`}
                    d={`M0 ${mid} C 28 ${mid}, 28 ${cy}, 56 ${cy}`}
                  />
                );
              })}
            </svg>
            <ul className="nodes">
              {agents.map((a) => {
                const status = visualStatus(a.id, sessions);
                const s = stats[a.id];
                const label = t(`agents.status.${status}`);
                return (
                  <li key={a.id} style={{ height: ROW }}>
                    <button
                      type="button"
                      className={`node node--agent node--${status}`}
                      aria-label={t("activity.openDiff", { name: a.name })}
                      aria-pressed={selected === a.id}
                      onClick={() => setSelected(selected === a.id ? null : a.id)}
                    >
                      <div className="node-top">
                        <StatusDot status={status} label={label} />
                        <strong className="node-name">{a.name}</strong>
                        {profiles.find((p) => p.id === a.profileId) !== undefined && (
                          <RoleBadge role={profiles.find((p) => p.id === a.profileId)?.role ?? "custom"} />
                        )}
                        <span className="badge">{a.cliId === null ? t("activity.shell") : (cliNames[a.cliId] ?? a.cliId)}</span>
                      </div>
                      <div className="mono small muted node-branch">
                        <GitBranch size={11} aria-hidden="true" /> {a.branch}
                      </div>
                      <div className="node-stats mono small">
                        {s === undefined ? (
                          <span
                            className="skeleton skeleton-stat"
                            role="status"
                            aria-label={t("activity.statsLoading")}
                          />
                        ) : (
                          <>
                            <span className="add">+{s.insertions}</span>{" "}
                            <span className="del">−{s.deletions}</span>{" "}
                            <span className="muted">{t("activity.files", { count: s.filesChanged })}</span>
                          </>
                        )}
                      </div>
                      <div className="node-usage mono small">
                        <UsageLine
                          totals={usageState.data === undefined ? undefined : (usageByAgent.get(a.id) ?? sumTotals([]))}
                          failed={usageFailed}
                        />
                      </div>
                    </button>
                  </li>
                );
              })}
            </ul>
          </>
        )}
      </div>
      <StationPanel projectId={project.id} />
      <UsagePanel projectId={project.id} projectName={project.name} onOpenSettings={onOpenSettings} />
      {selectedAgent !== null && (
        <DiffView
          key={selectedAgent.id}
          agentId={selectedAgent.id}
          agentName={selectedAgent.name}
          refreshKey={tick}
          onClose={() => setSelected(null)}
        />
      )}
    </section>
  );
}

export default ActivityGraph;
