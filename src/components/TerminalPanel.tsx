import { useRef, useState } from "react";
import { createPortal } from "react-dom";
import Splitter, { usePaneSize } from "./Splitter";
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
import { useShortcuts } from "../shortcuts";
import { ctxProps } from "./ContextMenu";
import { invoke } from "@tauri-apps/api/core";
import { useToast } from "../hooks/useToast";
import type { SessionInfo } from "../hooks/useSessions";

interface Props {
  sessions: SessionInfo[];
  activeId: number | null;
  onSelect: (id: number) => void;
  onClose: (id: number) => void;
  /** Sessions en cours de fermeture. */
  closing?: ReadonlySet<number>;
  /** Masque le panneau sans démonter les terminaux (hors vue projet). */
  hidden?: boolean;
  /** Élément du tiroir d'un agent : le panneau s'y loge (onglet Terminal) au lieu du bas de l'écran. */
  dock?: HTMLElement | null;
}

const MIN_H = 120;

function TerminalPanel({ sessions, activeId, onSelect, onClose, closing, hidden, dock = null }: Props) {
  const { t } = useTranslation();
  const projects = projectsRes.use("all").data ?? [];
  const clis = clisRes.use("all").data ?? [];
  // Les agents viennent du cache partagé (déjà chargé par la barre latérale).
  const agents = agentsRes.useLoaded().flat();
  const profiles = profilesRes.use("all").data ?? [];
  const mcp = useMcpInfo();
  const pane = usePaneSize("terminal", 320, MIN_H, () => Math.max(MIN_H, Math.round(window.innerHeight * 0.6)));
  const height = pane.size;
  const [collapsedRaw, setCollapsed] = useState<boolean>(false);
  const collapsed = collapsedRaw && dock === null;
  const armed = useRef<{ id: number; at: number } | null>(null);
  const toast = useToast();

  // Raccourcis : sans effet quand le panneau est absent ou masqué.
  const usable = sessions.length > 0 && hidden !== true;
  const cycle = (step: number): boolean => {
    if (!usable) return false;
    const i = sessions.findIndex((s) => s.sessionId === activeId);
    const next = sessions[(Math.max(i, 0) + step + sessions.length) % sessions.length];
    if (next === undefined) return false;
    onSelect(next.sessionId);
    setCollapsed(false);
    return true;
  };
  useShortcuts({
    closeTab: () => {
      if (!usable || activeId === null || closing?.has(activeId) === true) return false;
      // Un agent en cours serait tué : il faut un second Ctrl+W dans les 3 s.
      const running = sessions.find((s) => s.sessionId === activeId)?.status === "running";
      const now = Date.now();
      if (running && (armed.current?.id !== activeId || now - armed.current.at > 3000)) {
        armed.current = { id: activeId, at: now };
        toast.info(t("shortcuts.closeRunningConfirm"));
        return true;
      }
      armed.current = null;
      onClose(activeId);
      return true;
    },
    nextTab: () => cycle(1),
    prevTab: () => cycle(-1),
    toggleTerminal: () => {
      if (!usable) return false;
      setCollapsed((c) => !c);
      return true;
    },
  });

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

  const docked = dock !== null;
  const panel = (
    <div
      className={docked ? "termpanel termpanel--docked" : collapsed ? "termpanel termpanel--collapsed" : "termpanel"}
      style={{ ...(collapsed || docked ? {} : { height }), ...(hidden ? { display: "none" } : {}) }}
    >
      {!collapsed && !docked && <Splitter pane={pane} orientation="horizontal" reverse label={t("panes.terminal")} />}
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
              <span
                key={s.sessionId}
                className={s.sessionId === activeId ? "tab tab--active" : "tab"}
                {...ctxProps(() => [
                  ...(s.status === "running"
                    ? [
                        {
                          id: "stop",
                          label: t("ctx.stop"),
                          onSelect: () => void invoke<void>("kill_terminal", { id: s.sessionId }).catch(() => undefined),
                        },
                      ]
                    : []),
                  { id: "close", label: t("ctx.close"), onSelect: () => onClose(s.sessionId) },
                  {
                    id: "close-others",
                    label: t("ctx.closeOthers"),
                    disabled: sessions.length < 2,
                    onSelect: () => sessions.filter((x) => x.sessionId !== s.sessionId).forEach((x) => onClose(x.sessionId)),
                  },
                  {
                    id: "close-finished",
                    label: t("ctx.closeFinished"),
                    disabled: !sessions.some((x) => x.status === "exited"),
                    onSelect: () => sessions.filter((x) => x.status === "exited").forEach((x) => onClose(x.sessionId)),
                  },
                ])}
              >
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
                    <span title={t(`roles.${role(s) ?? "custom"}`)}>
                    <RoleIcon role={role(s) ?? "custom"} size={14} />
                  </span>
                  )}
                  <StatusDot status={kind} label={status} />
                  <span className="tab-label">{label(s)}</span>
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
        {!docked && (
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
        )}
      </div>
      <div className="termbody" hidden={collapsed}>
        {sessions.map((s) => (
          <Terminal key={s.sessionId} sessionId={s.sessionId} active={s.sessionId === activeId} />
        ))}
      </div>
    </div>
  );
  return dock === null ? panel : createPortal(panel, dock);
}

export default TerminalPanel;
