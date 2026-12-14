import { useTranslation } from "react-i18next";
import { formatUsd } from "../format";
import { clisRes } from "../hooks/data";
import type { Share, TodayShare } from "../hooks/share";

/** « 4 % » ou « < 1 % ». */
export function formatPercent(p: number, lng: string): string {
  if (p > 0 && p < 1) return `< ${new Intl.NumberFormat(lng).format(1)} %`;
  return `${new Intl.NumberFormat(lng, { maximumFractionDigits: p < 10 ? 1 : 0 }).format(p)} %`;
}

/** « ≈ 4 % » quand la part repose sur une estimation, « 4 % » quand le quota est mesuré. */
export function formatShare(s: Share, lng: string): string {
  return `${s.estimated ? "≈ " : ""}${formatPercent(s.percent, lng)}`;
}

/** Libellé complet : « 4 % du quota 5 h », avec l'origine du chiffre si c'est une estimation. */
export function useShareLabel(): (s: Share) => string {
  const { t, i18n } = useTranslation();
  return (s) => {
    const base = t("share.label", { pct: formatShare(s, i18n.language), basis: t(`share.basis.${s.basis}`) });
    if (!s.estimated || s.basis !== "week") return base;
    const usd = formatUsd(s.capacityUsd, i18n.language);
    const note =
      s.calibratedAt === null
        ? t("share.estimated", { usd })
        : t("share.calibrated", { usd, date: new Date(s.calibratedAt).toLocaleDateString(i18n.language) });
    return `${base} (${note})`;
  };
}

interface Props {
  usd: number;
  share: Share | null | undefined;
  /** Texte à la place du `$` quand il n'y a pas de pourcentage (ex. « — »). */
  fallback?: string;
  testId?: string;
}

/** Pourcentage du quota en premier, le `$` en second plan (plus petit, avec infobulle). */
function CostShare({ usd, share, fallback, testId }: Props) {
  const { i18n } = useTranslation();
  const label = useShareLabel();
  const money = fallback ?? formatUsd(usd, i18n.language);
  if (share === null || share === undefined) return <span data-testid={testId}>{money}</span>;
  return (
    <span className="cost-share" title={`${label(share)} · ${money}`} data-testid={testId}>
      <strong className="cost-share-pct">{formatShare(share, i18n.language)}</strong>
      <small className="cost-share-usd">{money}</small>
    </span>
  );
}

/** Texte multi-lignes : une ligne par CLI (« Claude : 4 % du quota 5 h · $0.12 »). */
export function useTodayTip(): (today: TodayShare | undefined, usd: number) => string {
  const { i18n } = useTranslation();
  const label = useShareLabel();
  const clis = clisRes.use("all").data;
  return (today, usd) => {
    const name = (id: string): string => clis?.find((c) => c.id === id)?.name ?? id;
    const lines = (today?.perCli ?? []).map(
      (c) => `${name(c.cliId)} : ${c.share === null ? "" : `${label(c.share)} · `}${formatUsd(c.usd, i18n.language)}`,
    );
    if (lines.length === 0 || (today?.headline?.basis === "day" && today.headlineCli === null)) {
      if (today?.headline) lines.unshift(label(today.headline));
    }
    return [...lines, formatUsd(usd, i18n.language)].filter((l, i, a) => a.indexOf(l) === i).join("\n");
  };
}

/** Total d'un jour : % de la CLI la plus consommée en tête, détail par CLI en infobulle. */
export function TodayCost({ usd, today, testId }: { usd: number; today: TodayShare | undefined; testId?: string }) {
  const { i18n } = useTranslation();
  const tip = useTodayTip();
  const money = formatUsd(usd, i18n.language);
  if (today?.headline === null || today === undefined) return <span data-testid={testId}>{money}</span>;
  return (
    <span className="cost-share" title={tip(today, usd)} data-testid={testId}>
      <strong className="cost-share-pct">{formatShare(today.headline, i18n.language)}</strong>
      <small className="cost-share-usd">{money}</small>
    </span>
  );
}

export default CostShare;
