import { useEffect } from "react";
import { useTranslation } from "react-i18next";
import { Loader2, RotateCcw, X } from "lucide-react";
import Splitter, { usePaneSize } from "./Splitter";
import DiffView from "./DiffView";
import BackstagePanel from "./BackstagePanel";
import PreviewPanel, { type PreviewTarget } from "./PreviewPanel";
import type { Agent } from "../hooks/data";

export const DRAWER_TABS = ["diff", "terminal", "preview", "backstage"] as const;
export type DrawerTab = (typeof DRAWER_TABS)[number];

interface Props {
  agent: Agent;
  tab: DrawerTab;
  onTab: (tab: DrawerTab) => void;
  onClose: () => void;
  /** Change à chaque rafraîchissement (sessions, minuterie). */
  refreshKey: number;
  /** Aperçus affichés dans l'onglet Aperçu (un, ou deux pour comparer). */
  previewTargets: PreviewTarget[];
  onRemovePreview: (agentId: number) => void;
  /** Reprise d'un agent interrompu : absent si l'agent n'est pas concerné. */
  resume?: { busy: boolean; fallback: boolean; onResume: () => void };
  /** Reçoit l'élément où App loge le panneau des terminaux (null quand l'onglet se ferme). */
  onTermSlot: (el: HTMLElement | null) => void;
}

/** Tiroir unique d'un agent : diff et revue, terminal, aperçu et coulisses. */
function AgentDrawer({ agent, tab, onTab, onClose, refreshKey, previewTargets, onRemovePreview, resume, onTermSlot }: Props) {
  const { t } = useTranslation();
  const pane = usePaneSize("drawer", 600, 360, () => Math.max(360, Math.min(1100, window.innerWidth - 460)));

  // Échap ferme le tiroir, sauf dans le terminal où la touche appartient à la CLI.
  useEffect(() => {
    if (tab === "terminal") return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !e.defaultPrevented) onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [tab, onClose]);

  return (
    <aside
      className="drawer"
      style={{ width: pane.size }}
      aria-label={t("drawer.title", { name: agent.name })}
      data-testid="agent-drawer"
    >
      <Splitter pane={pane} orientation="vertical" reverse label={t("panes.drawer")} />
      <header className="drawer-head">
        <h3>{t("drawer.title", { name: agent.name })}</h3>
        <div className="drawer-actions">
          {resume !== undefined && (
            <button
              type="button"
              className="btn btn--soft btn--sm"
              title={t(resume.fallback ? "resume.fallbackHint" : "resume.nativeHint")}
              disabled={resume.busy}
              data-testid="drawer-resume"
              onClick={resume.onResume}
            >
              {resume.busy ? <Loader2 size={13} className="spin" aria-hidden="true" /> : <RotateCcw size={13} aria-hidden="true" />}{" "}
              {t("resume.one")}
            </button>
          )}
          <button type="button" className="icon-btn" aria-label={t("drawer.close")} title={t("drawer.close")} data-testid="drawer-close" onClick={onClose}>
            <X size={16} aria-hidden="true" />
          </button>
        </div>
      </header>
      <div role="tablist" aria-label={t("drawer.tabs")} className="drawer-tabs">
        {DRAWER_TABS.map((id) => (
          <button
            key={id}
            type="button"
            role="tab"
            aria-selected={tab === id}
            className={tab === id ? "drawer-tab drawer-tab--active" : "drawer-tab"}
            data-testid={`drawer-tab-${id}`}
            onClick={() => onTab(id)}
          >
            {t(`drawer.tab.${id}`)}
          </button>
        ))}
      </div>
      <div className="drawer-pane" role="tabpanel">
        {tab === "diff" && (
          <DiffView
            key={agent.id}
            agentId={agent.id}
            agentName={agent.name}
            cliId={agent.cliId}
            isReviewer={agent.reviewOf !== null}
            refreshKey={refreshKey}
            drawerWidth={pane.size}
          />
        )}
        {tab === "terminal" && <div className="drawer-term" ref={onTermSlot} data-testid="drawer-term" />}
        {tab === "preview" && <PreviewPanel targets={previewTargets} onRemove={onRemovePreview} />}
        {tab === "backstage" && (
          <div className="drawer-scroll">
            <BackstagePanel key={`bs-${agent.id}`} agentId={agent.id} refreshKey={refreshKey} />
          </div>
        )}
      </div>
    </aside>
  );
}

export default AgentDrawer;
