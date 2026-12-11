/** Formats de nombres, monnaie et durées selon la langue (Intl). */

export function formatTokens(n: number, lng: string): string {
  return new Intl.NumberFormat(lng, { notation: "compact", maximumFractionDigits: 1 }).format(n);
}

export function formatInt(n: number, lng: string): string {
  return new Intl.NumberFormat(lng, { maximumFractionDigits: 0 }).format(n);
}

export function formatUsd(n: number, lng: string): string {
  const digits = n > 0 && n < 0.01 ? 3 : 2;
  return new Intl.NumberFormat(lng, {
    style: "currency",
    currency: "USD",
    currencyDisplay: "narrowSymbol",
    minimumFractionDigits: digits,
    maximumFractionDigits: digits,
  }).format(n);
}

export function formatDateTime(ms: number, lng: string): string {
  return new Intl.DateTimeFormat(lng, { dateStyle: "short", timeStyle: "short" }).format(new Date(ms));
}

/** Heure de remise à zéro : l'heure seule si c'est dans moins de 24 h, sinon avec le jour. */
export function formatReset(seconds: number, lng: string, nowMs: number = Date.now()): string {
  const ms = seconds * 1000;
  const sameDay = Math.abs(ms - nowMs) < 24 * 3_600_000;
  return new Intl.DateTimeFormat(
    lng,
    sameDay
      ? { hour: "2-digit", minute: "2-digit" }
      : { weekday: "short", hour: "2-digit", minute: "2-digit" },
  ).format(new Date(ms));
}

export function formatDuration(ms: number): string {
  const min = Math.floor(ms / 60_000);
  if (min < 1) return "< 1 min";
  if (min < 60) return `${min} min`;
  return `${Math.floor(min / 60)} h ${String(min % 60).padStart(2, "0")}`;
}
