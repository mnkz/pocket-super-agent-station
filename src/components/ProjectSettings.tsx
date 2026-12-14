import { useTranslation } from "react-i18next";
import AutonomyBar from "./AutonomyBar";
import AuditPanel from "./AuditPanel";
import BestOfPanel from "./BestOfPanel";
import NightPanel from "./NightPanel";
import ProjectSkillsPanel from "./ProjectSkillsPanel";
import ProjectTypePanel from "./ProjectTypePanel";
import RulesPanel from "./RulesPanel";
import StationPanel from "./StationPanel";
import UsagePanel from "./UsagePanel";

export const PROJECT_SECTIONS = ["skills", "rules", "autonomy", "auto", "station", "usage"] as const;
export type ProjectSection = (typeof PROJECT_SECTIONS)[number];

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
  return (
    <div className="proj-settings" data-testid="project-settings">
      <div className="seg" role="group" aria-label={t("nav.sections.label")}>
        {PROJECT_SECTIONS.map((id) => (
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
          <AuditPanel projectId={projectId} />
        </>
      )}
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
