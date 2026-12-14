import type { ParseKeys } from "i18next";
import { useEffect, useRef, type KeyboardEvent } from "react";
import { useTranslation } from "react-i18next";
import {
  ArrowLeft,
  Gauge,
  HardDrive,
  Info,
  KeyRound,
  Search,
  SlidersHorizontal,
  SquareTerminal,
  X,
  type LucideIcon,
} from "lucide-react";

export type SettingsCategoryId = "general" | "agents" | "vault" | "routing" | "data" | "about";

interface SettingsBlock {
  /** Identifiant d'ancre du bloc dans la page. */
  id: string;
  /** Clé i18n des mots-clés de recherche. */
  kw: ParseKeys;
  /** Clé i18n du titre du bloc. */
  title: ParseKeys;
  /** Réservé au mode Avancé : absent du menu sinon, mais atteignable par la palette. */
  expert?: boolean;
}

interface SettingsCategory {
  id: SettingsCategoryId;
  icon: LucideIcon;
  expert?: boolean;
  blocks: readonly SettingsBlock[];
}

export const SETTINGS_CATEGORIES: readonly SettingsCategory[] = [
  {
    id: "general",
    icon: SlidersHorizontal,
    blocks: [
      { id: "set-general", kw: "settings.nav.kw.general", title: "settings.general.title" },
      { id: "set-notif", kw: "settings.nav.kw.notif", title: "settings.notifications.title" },
      { id: "set-guide", kw: "settings.nav.kw.guide", title: "settings.guide.title" },
    ],
  },
  {
    id: "agents",
    icon: SquareTerminal,
    blocks: [
      { id: "set-clis", kw: "settings.nav.kw.clis", title: "settings.cli.title" },
      { id: "set-profiles", kw: "settings.nav.kw.profiles", title: "profiles.title" },
    ],
  },
  {
    id: "vault",
    icon: KeyRound,
    blocks: [{ id: "set-vault", kw: "settings.nav.kw.vault", title: "vault.title" }],
  },
  {
    id: "routing",
    icon: Gauge,
    expert: true,
    blocks: [
      { id: "set-routing", kw: "settings.nav.kw.routing", title: "routing.title" },
      { id: "set-compact", kw: "settings.nav.kw.compact", title: "compact.title" },
    ],
  },
  {
    id: "data",
    icon: HardDrive,
    blocks: [
      { id: "set-disk", kw: "settings.nav.kw.disk", title: "disk.title" },
      { id: "set-skills-lib", kw: "settings.nav.kw.skillsLib", title: "skillsLib.settings.title" },
      { id: "set-advanced", kw: "settings.nav.kw.advanced", title: "settings.advanced.title" },
      { id: "set-diagnostic", kw: "settings.nav.kw.diagnostic", title: "diagnostic.title", expert: true },
    ],
  },
  {
    id: "about",
    icon: Info,
    blocks: [{ id: "set-about", kw: "settings.nav.kw.about", title: "settings.about.title" }],
  },
];

export const SETTINGS_CAT_STORAGE_KEY = "psas.settings.category";

export function categoryOfBlock(blockId: string): SettingsCategoryId | null {
  return SETTINGS_CATEGORIES.find((c) => c.blocks.some((b) => b.id === blockId))?.id ?? null;
}

export function isCategoryId(v: string | null): v is SettingsCategoryId {
  return SETTINGS_CATEGORIES.some((c) => c.id === v);
}

const fold = (s: string): string =>
  s
    .toLowerCase()
    .normalize("NFD")
    .replace(/[̀-ͯ]/g, "");

interface Props {
  /** Mode Avancé actif : affiche aussi les catégories et blocs experts. */
  advanced: boolean;
  category: SettingsCategoryId;
  query: string;
  onQuery: (q: string) => void;
  onSelect: (category: SettingsCategoryId, blockId: string | null) => void;
  onBack: () => void;
}

/** Barre latérale des paramètres : remplace la navigation habituelle tant que la page est ouverte. */
export default function SettingsNav({ advanced, category, query, onQuery, onSelect, onBack }: Props) {
  const { t } = useTranslation();
  const listRef = useRef<HTMLDivElement>(null);
  const q = fold(query.trim());

  const entries = SETTINGS_CATEGORIES.filter((c) => advanced || c.expert !== true).map((c) => {
    const label = t(`settings.nav.categories.${c.id}.title`);
    const catHit = q === "" || fold(label).includes(q);
    const blocks = c.blocks.filter((b) => advanced || b.expert !== true).filter(
      (b) => q === "" || catHit || fold(t(b.title)).includes(q) || fold(t(b.kw)).includes(q),
    );
    return { cat: c, label, blocks, show: q === "" ? true : blocks.length > 0 };
  }).filter((e) => e.show);

  // La recherche change de catégorie si l'affichée n'est plus dans les résultats.
  const firstHit = entries[0]?.cat.id;
  const currentHit = entries.some((e) => e.cat.id === category);
  useEffect(() => {
    if (q !== "" && firstHit !== undefined && !currentHit) onSelect(firstHit, null);
  }, [q, firstHit, currentHit, onSelect]);

  const items = (): HTMLButtonElement[] =>
    Array.from(listRef.current?.querySelectorAll<HTMLButtonElement>("button[data-nav]") ?? []);

  const onListKey = (e: KeyboardEvent<HTMLDivElement>) => {
    const list = items();
    const i = list.indexOf(document.activeElement as HTMLButtonElement);
    if (i < 0) return;
    let next = -1;
    if (e.key === "ArrowDown") next = Math.min(list.length - 1, i + 1);
    else if (e.key === "ArrowUp") next = Math.max(0, i - 1);
    else if (e.key === "Home") next = 0;
    else if (e.key === "End") next = list.length - 1;
    if (next < 0) return;
    e.preventDefault();
    list[next]?.focus();
  };

  return (
    <aside className="sidebar settings-nav">
      <header className="settings-nav-head">
        <button type="button" className="btn btn--ghost settings-nav-back" onClick={onBack} data-testid="settings-back">
          <ArrowLeft size={14} aria-hidden="true" /> {t("settings.nav.back")}
          <kbd className="settings-kbd">{t("settings.nav.esc")}</kbd>
        </button>
        <h2 className="settings-nav-title">{t("settings.title")}</h2>
        <div className="settings-search">
          <Search size={14} aria-hidden="true" />
          <input
            type="search"
            value={query}
            placeholder={t("settings.nav.search")}
            aria-label={t("settings.nav.searchLabel")}
            data-testid="settings-search"
            onChange={(e) => onQuery(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "ArrowDown") {
                e.preventDefault();
                items()[0]?.focus();
              }
            }}
          />
          {query !== "" && (
            <button type="button" className="icon-btn" aria-label={t("settings.nav.clear")} onClick={() => onQuery("")}>
              <X size={14} aria-hidden="true" />
            </button>
          )}
        </div>
      </header>
      <nav className="sidebar-scroll settings-nav-list" aria-label={t("settings.nav.label")}>
        <div ref={listRef} onKeyDown={onListKey}>
          {entries.map(({ cat, label, blocks }) => {
            const Icon = cat.icon;
            return (
              <div key={cat.id} className="settings-nav-group">
                <button
                  type="button"
                  data-nav
                  className="settings-nav-item"
                  aria-current={category === cat.id ? "page" : undefined}
                  onClick={() => onSelect(cat.id, null)}
                >
                  <Icon size={14} aria-hidden="true" /> {label}
                </button>
                {q !== "" &&
                  blocks.map((b) => (
                    <button
                      key={b.id}
                      type="button"
                      data-nav
                      className="settings-nav-sub"
                      onClick={() => onSelect(cat.id, b.id)}
                    >
                      {t(b.title)}
                    </button>
                  ))}
              </div>
            );
          })}
          {entries.length === 0 && (
            <p className="muted small settings-nav-empty" role="status">
              {t("settings.nav.noResults")}
            </p>
          )}
        </div>
      </nav>
    </aside>
  );
}
