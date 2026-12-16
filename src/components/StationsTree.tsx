import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { Archive, ChevronRight, Plus } from "lucide-react";
import { agentsRes, type Agent } from "../hooks/data";
import { presetsRes } from "../hooks/station";
import { archiveStation, restoreStation, stationName, stationRowsRes, type StationRow } from "../hooks/stationRows";
import { emitIntent } from "../hooks/intents";
import { useNav } from "../hooks/nav";
import { errMsg } from "../hooks/resource";
import { useToast } from "../hooks/useToast";
import type { SessionInfo } from "../hooks/useSessions";
import { ctxProps } from "./ContextMenu";
import StatusDot, { visualStatus, type VisualStatus } from "./StatusDot";
import Agents from "./Agents";

interface Props {
  projectId: number;
  sessions: SessionInfo[];
  onOpen: (agent: Agent) => void;
  onBackstage: (agent: Agent) => void;
  openingId: number | null;
  onChanged: () => void;
}

/** État agrégé d'une station : un agent en cours l'emporte, puis un échec, puis la fin. */
function aggregate(statuses: VisualStatus[]): VisualStatus {
  if (statuses.includes("running")) return "running";
  if (statuses.includes("failed")) return "failed";
  if (statuses.length > 0 && statuses.every((s) => s === "ok")) return "ok";
  return statuses.includes("interrupted") ? "interrupted" : "none";
}

function loadFolded(key: string): Set<number> {
  try {
    const raw: unknown = JSON.parse(localStorage.getItem(key) ?? "[]");
    return new Set(Array.isArray(raw) ? raw.filter((n): n is number => typeof n === "number") : []);
  } catch {
    return new Set();
  }
}

/** Sidebar d'un projet : stations repliables, puis leurs agents. */
function StationsTree({ projectId, sessions, onOpen, onBackstage, openingId, onChanged }: Props) {
  const { t } = useTranslation();
  const toast = useToast();
  const { state, dispatch } = useNav();
  const agents = agentsRes.use(projectId).data;
  const rows = stationRowsRes.use(projectId).data;
  const presets = presetsRes.use(0).data;
  const foldKey = `stationsFolded:${projectId}`;
  const [folded, setFolded] = useState<Set<number>>(() => loadFolded(foldKey));
  const [showArchived, setShowArchived] = useState(false);

  // Les agents changent (création, fin) : les stations et leur coût suivent.
  const agentsSig = agents === undefined ? "" : agents.map((a) => `${a.id}:${a.sessionState ?? ""}`).join(",");
  useEffect(() => {
    if (agentsSig !== "") void stationRowsRes.reload(projectId);
  }, [agentsSig, projectId]);

  const toggle = (id: number) => {
    const next = new Set(folded);
    if (!next.delete(id)) next.add(id);
    setFolded(next);
    localStorage.setItem(foldKey, JSON.stringify([...next]));
  };

  const nameOf = (s: StationRow): string => stationName(t, presets, s);
  const run = (fn: () => Promise<void>) => {
    fn().catch((e: unknown) => toast.error(`${t("sidebarStations.failed")} : ${errMsg(e)}`));
  };

  const all = (rows ?? []).filter((s) => s.agentIds.length > 0 || s.presetId !== "legacy");
  const live = all.filter((s) => s.archivedAt === null && s.endedAt === null);
  const archived = all.filter((s) => s.archivedAt !== null);

  const statusOf = (s: StationRow): VisualStatus =>
    aggregate(
      (agents ?? [])
        .filter((a) => s.agentIds.includes(a.id))
        .map((a) => visualStatus(a.id, sessions, a.sessionState, a.sessionExit)),
    );

  const renderStation = (s: StationRow, isArchived: boolean) => {
    const open = !folded.has(s.id);
    const status = statusOf(s);
    const name = nameOf(s);
    const label = t(`agents.status.${status}`);
    return (
      <li key={s.id} className="station-node" data-testid="station-node">
        <div
          className="station-head"
          {...ctxProps(() => [
            isArchived
              ? { id: "restore", label: t("sidebarStations.restore"), onSelect: () => run(() => restoreStation(s.id, projectId)) }
              : { id: "archive", label: t("sidebarStations.archive"), onSelect: () => run(() => archiveStation(s.id, projectId)) },
            {
              id: "edit",
              label: t("sidebarStations.edit"),
              onSelect: () => emitIntent({ kind: "newStation", projectId, stationId: s.id }),
            },
          ])}
        >
          <button
            type="button"
            className="agent-closed-toggle station-toggle"
            aria-expanded={open}
            title={s.request}
            aria-label={t("sidebarStations.toggle", { name })}
            onClick={() => toggle(s.id)}
          >
            <ChevronRight size={12} className={open ? "agent-fold-open" : ""} aria-hidden="true" />
          </button>
          <button
            type="button"
            className="agent-closed-toggle station-toggle"
            aria-current={state.stationId === s.id && state.agentId === null && state.zone === "project"}
            title={s.request}
            data-testid="station-open"
            onClick={() => dispatch({ type: "open-station", projectId, stationId: s.id })}
          >
            <StatusDot status={status} label={label} />
            <span className="station-name">{name}</span>
            <span className="station-cost mono">{t("sidebarStations.cost", { cost: s.costUsd.toFixed(2) })}</span>
          </button>
        </div>
        {open && (
          <Agents
            projectId={projectId}
            ids={s.agentIds}
            sessions={sessions}
            onOpen={onOpen}
            onBackstage={onBackstage}
            openingId={openingId}
            onChanged={onChanged}
          />
        )}
      </li>
    );
  };

  return (
    <div className="stations" data-testid="stations-tree">
      <div className="section-head">
        <span className="section-title">{t("sidebarStations.title")}</span>
        <button
          type="button"
          className="icon-btn"
          aria-label={t("sidebarStations.new")}
          title={t("sidebarStations.new")}
          onClick={() => emitIntent({ kind: "newStation", projectId })}
        >
          <Plus size={14} aria-hidden="true" />
        </button>
      </div>
      {rows !== undefined && live.length === 0 && <p className="muted small">{t("sidebarStations.none")}</p>}
      <ul className="station-list">{live.map((s) => renderStation(s, false))}</ul>
      {archived.length > 0 && (
        <div className="agent-closed-head">
          <button type="button" className="agent-closed-toggle" aria-expanded={showArchived} onClick={() => setShowArchived((v) => !v)}>
            <Archive size={12} aria-hidden="true" />
            {t("sidebarStations.archived", { count: archived.length })}
          </button>
          {showArchived && <ul className="station-list">{archived.map((s) => renderStation(s, true))}</ul>}
        </div>
      )}
    </div>
  );
}

export default StationsTree;
