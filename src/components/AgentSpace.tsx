import { useTranslation } from "react-i18next";
import { Loader2, RotateCcw, X } from "lucide-react";
import Splitter, { usePaneSize } from "./Splitter";
import ChatPanel from "./ChatPanel";
import DiffView from "./DiffView";
import BackstagePanel from "./BackstagePanel";
import PreviewPanel, { type PreviewTarget } from "./PreviewPanel";
import { RoleIcon } from "./RoleBadge";
import type { Agent } from "../hooks/data";

export const AGENT_TABS = ["chat", "terminal", "diff", "review", "preview", "backstage"] as const;
export type AgentTab = (typeof AGENT_TABS)[number];
/** Onglets qui portent sur un agent précis (désactivés tant qu'aucun n'est choisi). */
const NEEDS_AGENT: ReadonlySet<AgentTab> = new Set(["diff", "review", "preview", "backstage"]);

interface Props {
  projectId: number;
  /** Agent choisi ; null : l'espace montre l'orchestrateur du projet. */
  agent: Agent | null;
  tab: AgentTab;
  onTab: (tab: AgentTab) => void;
  /** Revient à l'orchestrateur (désélectionne l'agent). */
  onClose: () => void;
  /** Agent dont le chat montre le fil (agent choisi ou terminal ouvert). */
  focusAgentId: number | null;
  onSelectAgent: (agentId: number) => void;
  onOpenTerminal: (sessionId: number) => void;
  /** Change à chaque rafraîchissement (sessions, minuterie). */
  refreshKey: number;
  previewTargets: PreviewTarget[];
  onRemovePreview: (agentId: number) => void;
  /** Reprise d'un agent interrompu : absent si l'agent n'est pas concerné. */
  resume?: { busy: boolean; fallback: boolean; onResume: () => void };
  /** Reçoit l'élément où App loge le panneau des terminaux. */
  onTermSlot: (el: HTMLElement | null) => void;
}

/** Espace de l'agent sélectionné : en-tête et onglets (chat, terminal, diff, revue, aperçu, infos). */
function AgentSpace({
  projectId,
  agent,
  tab,
  onTab,
  onClose,
  focusAgentId,
  onSelectAgent,
  onOpenTerminal,
  refreshKey,
  previewTargets,
  onRemovePreview,
  resume,
  onTermSlot,
}: Props) {
  const { t } = useTranslation();
  const pane = usePaneSize("agentSpace", 560, 320, () => Math.max(360, Math.min(1100, window.innerWidth - 460)));
  const active: AgentTab = agent === null && NEEDS_AGENT.has(tab) ? "chat" : tab;
  const title = agent === null ? t("agentSpace.orchestrator") : agent.name;

  return (
    <aside
      className="agent-space"
      style={{ width: pane.size, flexBasis: pane.size }}
      aria-label={t("agentSpace.title", { name: title })}
      data-testid="agent-space"
    >
      <Splitter pane={pane} orientation="vertical" label={t("panes.agentSpace")} />
      <header className="drawer-head">
        <h3 className="agent-space-title">
          <RoleIcon role={agent === null ? "orchestrator" : "custom"} size={14} /> {title}
        </h3>
        <div className="drawer-actions">
          {resume !== undefined && (
            <button
              type="button"
              className="btn btn--soft btn--sm"
              title={t(resume.fallback ? "resume.fallbackHint" : "resume.nativeHint")}
              disabled={resume.busy}
              data-testid="agent-resume"
              onClick={resume.onResume}
            >
              {resume.busy ? <Loader2 size={13} className="spin" aria-hidden="true" /> : <RotateCcw size={13} aria-hidden="true" />}{" "}
              {t("resume.one")}
            </button>
          )}
          {agent !== null && (
            <button type="button" className="icon-btn" aria-label={t("agentSpace.close")} title={t("agentSpace.close")} data-testid="agent-close" onClick={onClose}>
              <X size={16} aria-hidden="true" />
            </button>
          )}
        </div>
      </header>
      <div role="tablist" aria-label={t("agentSpace.tabs")} className="drawer-tabs">
        {AGENT_TABS.map((id) => (
          <button
            key={id}
            type="button"
            role="tab"
            aria-selected={active === id}
            disabled={agent === null && NEEDS_AGENT.has(id)}
            className={active === id ? "drawer-tab drawer-tab--active" : "drawer-tab"}
            data-testid={`agent-tab-${id}`}
            onClick={() => onTab(id)}
          >
            {t(`agentSpace.tab.${id}`)}
          </button>
        ))}
      </div>
      <div className="drawer-pane" role="tabpanel">
        <div className="agent-space-chat" hidden={active !== "chat"}>
          <ChatPanel projectId={projectId} focusAgentId={focusAgentId} onSelectAgent={onSelectAgent} onOpenTerminal={onOpenTerminal} embedded />
        </div>
        {/* Toujours monté : les terminaux gardent leur sortie quand on change d'onglet. */}
        <div className="drawer-term" ref={onTermSlot} hidden={active !== "terminal"} data-testid="agent-term" />
        {agent !== null && (active === "diff" || active === "review") && (
          <DiffView
            key={`${active}-${agent.id}`}
            agentId={agent.id}
            agentName={agent.name}
            cliId={agent.cliId}
            isReviewer={agent.reviewOf !== null}
            refreshKey={refreshKey}
            drawerWidth={pane.size}
            mode={active}
          />
        )}
        {active === "preview" && <PreviewPanel targets={previewTargets} onRemove={onRemovePreview} />}
        {agent !== null && active === "backstage" && (
          <div className="drawer-scroll">
            <BackstagePanel key={`bs-${agent.id}`} agentId={agent.id} refreshKey={refreshKey} />
          </div>
        )}
      </div>
    </aside>
  );
}

export default AgentSpace;
