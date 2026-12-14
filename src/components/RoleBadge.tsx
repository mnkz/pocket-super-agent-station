import { useTranslation } from "react-i18next";
import { Code, Eye, FlaskConical, Palette, Search, Sparkles, Workflow, type LucideIcon } from "lucide-react";
import type { Role } from "../hooks/profiles";

export const ROLE_ICONS: Record<Role, LucideIcon> = {
  orchestrator: Workflow,
  dev: Code,
  reviewer: Eye,
  tester: FlaskConical,
  researcher: Search,
  designer: Palette,
  custom: Sparkles,
};

/** Icône seule d'un rôle. */
export function RoleIcon({ role, size = 12 }: { role: Role; size?: number }) {
  const Icon = ROLE_ICONS[role];
  return <Icon size={size} aria-hidden="true" />;
}

/** Icône et nom du rôle. */
function RoleBadge({ role }: { role: Role }) {
  const { t } = useTranslation();
  return (
    <span className="role-badge">
      <RoleIcon role={role} />
      {t(`roles.${role}`)}
    </span>
  );
}

export default RoleBadge;
