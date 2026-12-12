import { useTranslation } from "react-i18next";
import { Brain, Feather, Gauge, type LucideIcon } from "lucide-react";
import type { Tier } from "../hooks/routing";

export const TIER_ICONS: Record<Tier, LucideIcon> = {
  light: Feather,
  standard: Gauge,
  heavy: Brain,
};

/** Badge discret du niveau de modèle choisi par le routage. */
function TierBadge({ tier }: { tier: Tier }) {
  const { t } = useTranslation();
  const Icon = TIER_ICONS[tier];
  return (
    <span className={`tier-badge tier-badge--${tier}`} title={t("routing.badgeHint", { tier: t(`routing.tier.${tier}`) })}>
      <Icon size={11} aria-hidden="true" />
      {t(`routing.tier.${tier}`)}
    </span>
  );
}

export default TierBadge;
