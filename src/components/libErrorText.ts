import type { TFunction } from "i18next";
import { libError } from "../hooks/skills";

/** Taille lisible (Ko, Mo, Go). */
export function fmtBytes(n: number): string {
  if (n >= 1024 ** 3) return `${(n / 1024 ** 3).toFixed(1)} Go`;
  if (n >= 1024 ** 2) return `${(n / 1024 ** 2).toFixed(n >= 100 * 1024 ** 2 ? 0 : 1)} Mo`;
  if (n >= 1024) return `${Math.round(n / 1024)} Ko`;
  return `${n} o`;
}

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
    case "BAD_TARGET":
      return t("skillsLib.err.badTarget");
    case "NO_SKILL_MD":
      return t("skillsLib.err.noSkillMd");
    case "UNSAFE_ARCHIVE":
      return t("skillsLib.err.unsafe", { path: arg });
    case "ARCHIVE_INVALID":
      return t("skillsLib.err.archiveInvalid");
    case "TOO_MANY_FILES": {
      const [n = "", max = ""] = arg.split(":");
      return t("skillsLib.err.tooManyFiles", { n: Number(n).toLocaleString(), max: Number(max).toLocaleString() });
    }
    case "TOO_BIG": {
      const [n = "0", max = "0"] = arg.split(":");
      return t("skillsLib.err.tooBig", { size: fmtBytes(Number(n)), max: fmtBytes(Number(max)) });
    }
    case "ARCHIVE_TOO_BIG": {
      const [n = "0", max = "0"] = arg.split(":");
      return t("skillsLib.err.archiveTooBig", { size: fmtBytes(Number(n)), max: fmtBytes(Number(max)) });
    }
    case "FILE_TOO_BIG": {
      const parts = arg.split(":");
      const max = parts.pop() ?? "0";
      return t("skillsLib.err.fileTooBig", { path: parts.join(":"), max: fmtBytes(Number(max)) });
    }
    case "HTTP":
      return t("skillsLib.err.http", { status: arg });
    case "EXCLUSION":
      return t("packs.err.exclusion");
    default:
      return raw;
  }
}
