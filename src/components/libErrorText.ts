import type { TFunction } from "i18next";
import { libError } from "../hooks/skills";

/** Message lisible pour un code d'erreur de la bibliothèque. */
export function libErrorText(t: TFunction, e: unknown): string {
  const { code, arg, raw } = libError(e);
  switch (code) {
    case "DISABLED":
      return t("skillsLib.err.disabled");
    case "RATE_LIMIT": {
      const reset = Number(arg);
      return t("skillsLib.err.rateLimit", {
        time: reset > 0 ? new Date(reset * 1000).toLocaleTimeString() : "…",
      });
    }
    case "BAD_TOKEN":
      return t("skillsLib.err.badToken");
    case "NOT_FOUND":
      return t("skillsLib.err.notFound");
    case "OFFLINE":
      return t("skillsLib.err.offline");
    case "NOT_PSAS":
      return t("skillsLib.err.notPsas");
    case "CONFLICT":
      return t("skillsLib.err.conflict");
    case "ACTIVE":
      return t("skillsLib.err.active");
    case "HIGH_RISK":
      return t("skillsLib.err.highRisk");
    case "EXCLUSION":
      return t("packs.err.exclusion");
    default:
      return raw;
  }
}
