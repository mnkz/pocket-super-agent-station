import { useRef, type KeyboardEvent } from "react";
import { useTranslation } from "react-i18next";
import "../nav.css";

export const PROJECT_TABS = ["request", "history", "settings"] as const;
export type ProjectTab = (typeof PROJECT_TABS)[number];

interface Props {
  tab: ProjectTab;
  onTab: (tab: ProjectTab) => void;
}

/** Onglets du projet : demande (chat et agents), historique, réglages. */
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
      {PROJECT_TABS.map((id) => (
        <button
          key={id}
          type="button"
          role="tab"
          className="proj-tab"
          aria-selected={tab === id}
          tabIndex={tab === id ? 0 : -1}
          data-testid={`proj-tab-${id}`}
          onClick={() => onTab(id)}
        >
          {t(`nav.tabs.${id}`)}
        </button>
      ))}
    </div>
  );
}
