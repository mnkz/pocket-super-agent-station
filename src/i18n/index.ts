import i18n from "i18next";
import { initReactI18next } from "react-i18next";
import fr from "./fr.json";
import en from "./en.json";

export const LANG_STORAGE_KEY = "lang";
export const resources = { fr: { translation: fr }, en: { translation: en } } as const;

declare module "i18next" {
  interface CustomTypeOptions {
    defaultNS: "translation";
    resources: (typeof resources)["fr"];
  }
}

/** Langue effective d'un réglage ("system" suit la langue du système). */
export function resolveLanguage(setting: string | null): "fr" | "en" {
  if (setting === "fr" || setting === "en") return setting;
  return navigator.language?.toLowerCase().startsWith("fr") ? "fr" : "en";
}

// Copie locale du réglage (Rust fait foi) : évite un flash de mauvaise langue au démarrage.
function initialLanguage(): "fr" | "en" {
  return resolveLanguage(localStorage.getItem(LANG_STORAGE_KEY));
}

void i18n.use(initReactI18next).init({
  resources,
  lng: initialLanguage(),
  fallbackLng: "en",
  interpolation: { escapeValue: false },
});

export default i18n;
