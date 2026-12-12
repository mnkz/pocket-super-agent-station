import { useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { ChevronDown, ChevronUp, Loader2, SquareTerminal, X } from "lucide-react";
import Terminal from "./Terminal";
import StatusDot from "./StatusDot";
import { agentsRes, clisRes, projectsRes } from "../hooks/data";
import { profilesRes } from "../hooks/profiles";
import { useMcpInfo } from "../hooks/mcp";
import { RoleIcon } from "./RoleBadge";
import TierBadge from "./TierBadge";
import { DEMO_CLI } from "../hooks/demo";
import type { SessionInfo } from "../hooks/useSessions";

interface Props {
  sessions: SessionInfo[];
  activeId: number | null;
  onSelect: (id: number) => void;
  onClose: (id: number) => void;
  /** Sessions en cours de fermeture. */
  closing?: ReadonlySet<number>;
}

const MIN_H = 120;

function TerminalPanel({ sessions, activeId, onSelect, onClose, closing }: Props) {
  const { t } = useTranslation();
  const projects = projectsRes.use("all").data ?? [];
  const clis = clisRes.use("all").data ?? [];
  // Les agents viennent du cache partagé (déjà chargé par la barre latérale).
  const agents = agentsRes.useLoaded().flat();
  const profiles = profilesRes.use("all").data ?? [];
  const mcp = useMcpInfo();
  const [height, setHeight] = useState<number>(320);
  const [collapsed, setCollapsed] = useState<boolean>(false);
  const drag = useRef<{ startY: number; startH: number } | null>(null);

  if (sessions.length === 0) return null;

  const label = (s: SessionInfo): string => {
    const base =
      (s.agentId !== null ? agents.find((a) => a.id === s.agentId)?.name : undefined) ??
      projects.find((p) => p.id === s.projectId)?.name ??
      String(s.projectId);
    const cli = s.cliId === null ? t("agents.shell") : s.cliId === DEMO_CLI ? t("demo.tabCli") : (clis.find((c) => c.id === s.cliId)?.name ?? s.cliId);
    return `${base} · ${cli}`;
  };

  const role = (s: SessionInfo) => {
    const pid = s.agentId === null ? undefined : agents.find((a) => a.id === s.agentId)?.profileId;
    return pid == null ? undefined : profiles.find((p) => p.id === pid)?.role;
  };

  const tier = (s: SessionInfo) => (s.agentId === null ? null : (agents.find((a) => a.id === s.agentId)?.tier ?? null));

  const maxH = () => Math.max(MIN_H, window.innerHeight - 180);
  const clamp = (h: number) => Math.min(maxH(), Math.max(MIN_H, h));

  return (
    <div className={collapsed ? "termpanel termpanel--collapsed" : "termpanel"} style={collapsed ? undefined : { height }}>
      <div
        className="resizer"
        role="separator"
        aria-orientation="horizontal"
        aria-label={t("terminal.resize")}
        aria-valuenow={height}
        aria-valuemin={MIN_H}
        tabIndex={collapsed ? -1 : 0}
        onPointerDown={(e) => {
          if (collapsed) return;
          e.currentTarget.setPointerCapture(e.pointerId);
          drag.current = { startY: e.clientY, startH: height };
        }}
        onPointerMove={(e) => {
          if (drag.current !== null) setHeight(clamp(drag.current.startH + drag.current.startY - e.clientY));
        }}
        onPointerUp={() => {
          drag.current = null;
        }}
        onKeyDown={(e) => {
          if (e.key === "ArrowUp") setHeight((h) => clamp(h + 24));
          if (e.key === "ArrowDown") setHeight((h) => clamp(h - 24));
        }}
      />
      <div className="tabbar">
        <div role="tablist" aria-label={t("terminal.tabs")} className="tabs">
          {sessions.map((s) => {
            const status =
              s.status === "running"
                ? t("terminal.running")
                : s.stopReason === "budget"
                  ? t("terminal.stoppedBudget")
                  : t("terminal.exited", { code: s.exitCode ?? "?" });
            const kind = s.status === "running" ? "running" : s.exitCode === 0 ? "ok" : "failed";
            return (
              <span key={s.sessionId} className={s.sessionId === activeId ? "tab tab--active" : "tab"}>
                <button
                  type="button"
                  role="tab"
                  className="tab-main"
                  aria-selected={s.sessionId === activeId}
                  onClick={() => {
                    onSelect(s.sessionId);
                    setCollapsed(false);
                  }}
                >
                  {role(s) === undefined ? (
                    <SquareTerminal size={14} aria-hidden="true" />
                  ) : (
                    <RoleIcon role={role(s) ?? "custom"} size={14} />
                  )}
                  <StatusDot status={kind} label={status} />
                  <span className="tab-label">{label(s)}</span>
                  {role(s) !== undefined && <span className="tab-role">{t(`roles.${role(s) ?? "custom"}`)}</span>}
                  {tier(s) !== null && <TierBadge tier={tier(s) ?? "standard"} />}
                  {role(s) === "orchestrator" && mcp.active && (
                    <span className="tag mcp-badge" title={t("mcp.badgeHint")}>
                      {t("mcp.badge")}
                    </span>
                  )}
                </button>
                <button
                  type="button"
                  className="icon-btn tab-close"
                  aria-label={t("terminal.closeTab", { name: label(s) })}
                  disabled={closing?.has(s.sessionId) === true}
                  aria-busy={closing?.has(s.sessionId) === true}
                  onClick={() => onClose(s.sessionId)}
                >
                  {closing?.has(s.sessionId) === true ? (
                    <Loader2 size={12} className="spin" aria-hidden="true" />
                  ) : (
                    <X size={12} aria-hidden="true" />
                  )}
                </button>
              </span>
            );
          })}
        </div>
        <button
          type="button"
          className="icon-btn"
          aria-label={collapsed ? t("terminal.expand") : t("terminal.collapse")}
          title={collapsed ? t("terminal.expand") : t("terminal.collapse")}
          aria-expanded={!collapsed}
          onClick={() => setCollapsed((c) => !c)}
        >
          {collapsed ? <ChevronUp size={16} aria-hidden="true" /> : <ChevronDown size={16} aria-hidden="true" />}
        </button>
      </div>
      <div className="termbody" hidden={collapsed}>
        {sessions.map((s) => (
          <Terminal key={s.sessionId} sessionId={s.sessionId} active={s.sessionId === activeId} />
        ))}
      </div>
    </div>
  );
}

export default TerminalPanel;
