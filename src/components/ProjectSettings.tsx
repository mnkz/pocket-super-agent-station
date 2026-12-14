import { useTranslation } from "react-i18next";
import { useAdvanced } from "../hooks/advanced";
import AutonomyBar from "./AutonomyBar";
import AuditPanel from "./AuditPanel";
import BestOfPanel from "./BestOfPanel";
import NightPanel from "./NightPanel";
import ProjectSkillsPanel from "./ProjectSkillsPanel";
import ProjectTypePanel from "./ProjectTypePanel";
import RulesPanel from "./RulesPanel";
import StationPanel from "./StationPanel";
import UsagePanel from "./UsagePanel";

export const PROJECT_SECTIONS = ["skills", "rules", "audit", "autonomy", "auto", "station", "usage"] as const;
export type ProjectSection = (typeof PROJECT_SECTIONS)[number];

/** Sections réservées au mode Avancé : absentes du menu sinon, mais atteignables par la palette. */
export const EXPERT_PROJECT_SECTIONS: readonly ProjectSection[] = ["audit"];

interface Props {
  projectId: number;
  projectName: string;
  section: ProjectSection;
  onSection: (section: ProjectSection) => void;
  onOpenSettings: () => void;
}

/** Onglet Réglages du projet : une section à la fois, chaque réglage à un seul endroit. */
export default function ProjectSettings({ projectId, projectName, section, onSection, onOpenSettings }: Props) {
  const { t } = useTranslation();
  const advanced = useAdvanced();
  return (
    <div className="proj-settings" data-testid="project-settings">
      <div className="seg" role="group" aria-label={t("nav.sections.label")}>
        {PROJECT_SECTIONS.filter((id) => advanced || !EXPERT_PROJECT_SECTIONS.includes(id) || id === section).map((id) => (
          <button key={id} type="button" aria-pressed={section === id} data-testid={`proj-section-${id}`} onClick={() => onSection(id)}>
            {t(`nav.sections.${id}`)}
          </button>
        ))}
      </div>
      {section === "skills" && <ProjectSkillsPanel projectId={projectId} />}
      {section === "rules" && (
        <>
          <ProjectTypePanel projectId={projectId} />
          <RulesPanel projectId={projectId} />
        </>
      )}
      {section === "audit" && <AuditPanel projectId={projectId} />}
      {section === "autonomy" && <AutonomyBar projectId={projectId} />}
      {section === "auto" && (
        <>
          <BestOfPanel projectId={projectId} />
          <NightPanel projectId={projectId} />
        </>
      )}
      {section === "station" && <StationPanel projectId={projectId} />}
      {section === "usage" && <UsagePanel projectId={projectId} projectName={projectName} onOpenSettings={onOpenSettings} />}
    </div>
  );
}
