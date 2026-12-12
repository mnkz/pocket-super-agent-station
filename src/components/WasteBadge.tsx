import { useTranslation } from "react-i18next";
import { Flame } from "lucide-react";
import { formatTokens } from "../format";
import { wasteRes } from "../hooks/waste";

/** Petit indicateur sur le nœud d'un agent quand une de ses sessions a un signal de gaspillage fort. */
function WasteBadge({ projectId, agentId }: { projectId: number; agentId: number }) {
  const { t, i18n } = useTranslation();
  const entry = wasteRes.use(projectId).data?.agents.find((a) => a.agentId === agentId);
  if (entry === undefined || entry.severity !== "high") return null;
  return (
    <span
      className="waste-badge"
      data-testid={`node-waste-${agentId}`}
      title={t("waste.badgeHint", { value: formatTokens(entry.wastedTokens, i18n.language) })}
    >
      <Flame size={11} aria-hidden="true" />
      {t("waste.badge")}
    </span>
  );
}

export default WasteBadge;
