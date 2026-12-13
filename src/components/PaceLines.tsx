import type { TFunction } from "i18next";
import { useTranslation } from "react-i18next";
import { formatClock, formatTokens, formatUsd } from "../format";
import type { CliPace, WindowPace } from "../hooks/live";

type T = TFunction;

/** Nom court d'une fenêtre de quota. */
export function paceWindowName(w: WindowPace, t: T): string {
  if (w.label === "5h" || w.windowMinutes === 300) return t("clis.quota.window.5h");
  if (w.label === "week" || w.windowMinutes === 10080) return t("clis.quota.window.week");
  return w.windowMinutes >= 1440
    ? t("clis.quota.window.days", { count: Math.round(w.windowMinutes / 1440) })
    : t("clis.quota.window.hours", { count: Math.round(w.windowMinutes / 60) });
}

/** « au rythme actuel : épuisé vers 15 h 40 » ; vide sans consommation récente. */
export function paceText(w: WindowPace, t: T, lng: string): string {
  if (w.exhaustAt === null) return t("pace.idle");
  const when = formatClock(w.exhaustAt, lng);
  return w.beforeReset ? t("pace.exhaustBefore", { when }) : t("pace.exhaust", { when });
}

/** Débit des 30 dernières minutes. */
export function rateText(p: CliPace, t: T, lng: string): string {
  return t("pace.rate", { tokens: formatTokens(p.tokensPerHour, lng), usd: formatUsd(p.usdPerHour, lng) });
}

/** Infobulle texte d'une CLI (une ligne par fenêtre). */
export function paceTip(p: CliPace, t: T, lng: string): string {
  return [rateText(p, t, lng), ...p.windows.map((w) => `${paceWindowName(w, t)} : ${paceText(w, t, lng)}`)].join("\n");
}

function PaceLines({ pace }: { pace: CliPace }) {
  const { t, i18n } = useTranslation();
  return (
    <div className="pace-rates small" data-testid={`pace-${pace.cliId}`}>
      <span className="muted">{rateText(pace, t, i18n.language)}</span>
      {pace.windows.map((w) => (
        <span key={w.label} className={w.beforeReset ? "pace-line pace-line--risk" : "pace-line"}>
          <span>{paceWindowName(w, t)}</span>
          <span>{paceText(w, t, i18n.language)}</span>
        </span>
      ))}
    </div>
  );
}

export default PaceLines;
