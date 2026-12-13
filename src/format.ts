/** Formats de nombres, monnaie et durées selon la langue (Intl). */

export function formatTokens(n: number, lng: string): string {
  return new Intl.NumberFormat(lng, { notation: "compact", maximumFractionDigits: 1 }).format(n);
}

export function formatInt(n: number, lng: string): string {
  return new Intl.NumberFormat(lng, { maximumFractionDigits: 0 }).format(n);
}

const BYTE_UNITS = ["byte", "kilobyte", "megabyte", "gigabyte", "terabyte"] as const;

/** Taille en octets (base 1024), unité adaptée, selon la langue. */
export function formatBytes(n: number, lng: string): string {
  let value = n;
  let i = 0;
  while (value >= 1024 && i < BYTE_UNITS.length - 1) {
    value /= 1024;
    i += 1;
  }
  // L'unité « byte » en anglais s'écrit « byte » : on force « B » pour les octets.
  if (i === 0) return `${new Intl.NumberFormat(lng, { maximumFractionDigits: 0 }).format(value)} B`;
  return new Intl.NumberFormat(lng, {
    style: "unit",
    unit: BYTE_UNITS[i],
    unitDisplay: "short",
    maximumFractionDigits: i === 0 ? 0 : value < 10 ? 2 : 1,
  }).format(value);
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

/** Jour court sans heure, ex. « 12/12/2026 ». Entrée `AAAA-MM-JJ`. */
export function formatDay(iso: string, lng: string): string {
  const [y = 1970, m = 1, d = 1] = iso.split("-").map(Number);
  return new Intl.DateTimeFormat(lng, { dateStyle: "short" }).format(new Date(y, m - 1, d));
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

/** Heure d'un événement prévu : « 15 h 40 » en français, « 3:40 PM » en anglais ; avec le jour au-delà de 24 h. */
export function formatClock(ms: number, lng: string, nowMs: number = Date.now()): string {
  const d = new Date(ms);
  const time = lng.startsWith("fr")
    ? `${d.getHours()} h ${String(d.getMinutes()).padStart(2, "0")}`
    : new Intl.DateTimeFormat(lng, { hour: "numeric", minute: "2-digit" }).format(d);
  if (Math.abs(ms - nowMs) < 24 * 3_600_000) return time;
  return `${new Intl.DateTimeFormat(lng, { weekday: "short" }).format(d)} ${time}`;
}
