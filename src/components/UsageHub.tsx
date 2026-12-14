import { useTranslation } from "react-i18next";
import { useAdvanced } from "../hooks/advanced";
import Savings from "./Savings";
import CliView from "./CliView";
import UsagePanel from "./UsagePanel";
import Proofs from "./Proofs";

export const USAGE_SECTIONS = ["savings", "clis", "project", "proofs"] as const;
export type UsageSection = (typeof USAGE_SECTIONS)[number];

/** Sections réservées au mode Avancé : absentes du menu sinon, mais atteignables par la palette. */
export const EXPERT_USAGE_SECTIONS: readonly UsageSection[] = ["proofs"];

interface Props {
  section: UsageSection;
  onSection: (section: UsageSection) => void;
  /** Projet courant : usage et gaspillage se lisent par projet. */
  project: { id: number; name: string } | null;
  onOpenSettings: () => void;
}

/** Page Consommation : économies, CLI, usage et gaspillage du projet, preuves et banc. */
export default function UsageHub({ section, onSection, project, onOpenSettings }: Props) {
  const { t } = useTranslation();
  const advanced = useAdvanced();
  return (
    <div className="usage-hub" data-testid="usage-hub">
      <div className="seg usage-hub-nav" role="group" aria-label={t("nav.usageSections.label")}>
        {USAGE_SECTIONS.filter((id) => advanced || !EXPERT_USAGE_SECTIONS.includes(id) || id === section).map((id) => (
          <button key={id} type="button" aria-pressed={section === id} data-testid={`usage-section-${id}`} onClick={() => onSection(id)}>
            {t(`nav.usageSections.${id}`)}
          </button>
        ))}
      </div>
      {section === "savings" && <Savings />}
      {section === "clis" && <CliView />}
      {section === "project" &&
        (project === null ? (
          <p className="muted small usage-hub-empty">{t("nav.usageSections.noProject")}</p>
        ) : (
          <UsagePanel projectId={project.id} projectName={project.name} onOpenSettings={onOpenSettings} />
        ))}
      {section === "proofs" && <Proofs />}
    </div>
  );
}
