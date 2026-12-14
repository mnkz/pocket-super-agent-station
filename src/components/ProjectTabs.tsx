import { useRef, type KeyboardEvent } from "react";
import { useTranslation } from "react-i18next";
import "../nav.css";

export const PROJECT_TABS = ["agents", "history", "missions", "rules", "auto", "skills", "usage"] as const;
export type ProjectTab = (typeof PROJECT_TABS)[number];

const HINTS: Partial<Record<ProjectTab, "nav.tabs.missionsHint" | "nav.tabs.rulesHint" | "nav.tabs.autoHint" | "nav.tabs.skillsHint">> = {
  missions: "nav.tabs.missionsHint",
  rules: "nav.tabs.rulesHint",
  auto: "nav.tabs.autoHint",
  skills: "nav.tabs.skillsHint",
};

interface Props {
  tab: ProjectTab;
  onTab: (tab: ProjectTab) => void;
}

/** Onglets de la section Projets : graphe des agents, historique, missions, règles, automatisations, consommation. */
export default function ProjectTabs({ tab, onTab }: Props) {
  const { t } = useTranslation();
  const ref = useRef<HTMLDivElement>(null);
  const onKey = (e: KeyboardEvent<HTMLDivElement>) => {
    const i = PROJECT_TABS.indexOf(tab);
    const next = e.key === "ArrowRight" ? i + 1 : e.key === "ArrowLeft" ? i - 1 : -1;
    if (next < 0 || next >= PROJECT_TABS.length) return;
    e.preventDefault();
    const target = PROJECT_TABS[next];
    if (target === undefined) return;
    onTab(target);
    ref.current?.querySelectorAll<HTMLButtonElement>("button")[next]?.focus();
  };
  return (
    <div ref={ref} className="proj-tabs" role="tablist" aria-label={t("nav.tabs.label")} onKeyDown={onKey}>
      {PROJECT_TABS.map((id) => {
        const hint = HINTS[id];
        return (
          <button
            key={id}
            type="button"
            role="tab"
            className="proj-tab"
            aria-selected={tab === id}
            tabIndex={tab === id ? 0 : -1}
            title={hint === undefined ? undefined : t(hint)}
            data-testid={`proj-tab-${id}`}
            onClick={() => onTab(id)}
          >
            {t(`nav.tabs.${id}`)}
          </button>
        );
      })}
    </div>
  );
}
