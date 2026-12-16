import { useCallback, useEffect, useId, useMemo, useRef, useState, type KeyboardEvent } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import {
  Archive,
  FlaskConical,
  Library,
  FolderGit2,
  GitCompare,
  Globe,
  LayoutDashboard,
  LayoutGrid,
  Play,
  Plus,
  RotateCcw,
  Search,
  Settings as SettingsIcon,
  Square,
  SquareTerminal,
  Swords,
  FileInput,
  History,
  Gauge,
  Keyboard,
  Moon,
  Stethoscope,
  type LucideIcon,
} from "lucide-react";
import "../palette.css";
import { runShortcut, shortcutText, useShortcuts, type ShortcutId } from "../shortcuts";
import { projectsRes, updateSettings, type Project } from "../hooks/data";
import { errMsg } from "../hooks/resource";
import { useToast } from "../hooks/useToast";
import { emitIntent } from "../hooks/intents";
import { useNav } from "../hooks/nav";
import { closeRequest, closeSummary } from "../hooks/closeRequest";
import { copyDiagnostic } from "../hooks/diagnostic";
import { missionRes, type MissionAgent } from "../hooks/mission";
import type { SettingsCategoryId } from "./SettingsNav";
import type { ProjectTab } from "./ProjectTabs";
import { EXPERT_PROJECT_SECTIONS, PROJECT_SECTIONS, type ProjectSection } from "./ProjectSettings";
import { EXPERT_USAGE_SECTIONS, USAGE_SECTIONS, type UsageSection } from "./UsageHub";

export interface PaletteNav {
  home: () => void;
  mission: () => void;
  bench: () => void;
  skills: () => void;
  usage: (section?: UsageSection) => void;
  settings: (cat?: SettingsCategoryId, block?: string) => void;
  project: (id: number, where?: { tab?: ProjectTab; section?: ProjectSection }) => void;
}

interface Props {
  project: Project | null;
  nav: PaletteNav;
  onOpenTerminal: (sessionId: number) => void;
}

type Section = "recent" | "go" | "project" | "agents" | "language";

interface Item {
  id: string;
  section: Section;
  label: string;
  /** Texte secondaire (projet de l'agent…). */
  hint?: string;
  /** Raccourci clavier affiché à droite. */
  shortcut?: ShortcutId;
  icon: LucideIcon;
  /** Mots en plus du libellé pour la recherche. */
  keywords?: string;
  run: () => void;
}

const SECTIONS: readonly Section[] = ["recent", "go", "project", "agents", "language"];
const RECENT_KEY = "psas.palette.recent";
const RECENT_MAX = 5;

/** Minuscules sans accents, caractère par caractère (les indices restent alignés sur le texte). */
const fold = (s: string): string =>
  Array.from(s)
    .map((c) => c.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase().slice(0, 1) || c)
    .join("");

const isBoundary = (s: string, i: number): boolean => i === 0 || /[\s\-_/:.·]/.test(s[i - 1] ?? "");

/** Correspondance floue (sous-suite) : score et positions, ou `null`. */
export function fuzzy(query: string, text: string): { score: number; at: number[] } | null {
  const q = fold(query).replace(/\s+/g, "");
  const s = fold(text);
  if (q === "") return { score: 0, at: [] };
  const at: number[] = [];
  let score = 0;
  let from = 0;
  let prev = -2;
  for (const ch of q) {
    // Préfère un début de mot ; sinon la première occurrence.
    let pos = -1;
    for (let i = s.indexOf(ch, from); i !== -1; i = s.indexOf(ch, i + 1)) {
      if (pos === -1) pos = i;
      if (isBoundary(s, i)) {
        pos = i;
        break;
      }
      if (i === prev + 1) {
        pos = i;
        break;
      }
    }
    if (pos === -1) return null;
    score += pos === prev + 1 ? 6 : isBoundary(s, pos) ? 5 : 1;
    score -= Math.min(pos - from, 6) * 0.1;
    at.push(pos);
    prev = pos;
    from = pos + 1;
  }
  // Lettres trop dispersées : ce n'est pas une vraie correspondance.
  if (at.length > 1 && (at[at.length - 1] ?? 0) - (at[0] ?? 0) + 1 > q.length * 2 + 2) return null;
  return { score: score - s.length * 0.01, at };
}

/** Chemin raccourci à gauche : les deux derniers dossiers, précédés de « … ». */
function shortPath(path: string): string {
  const parts = path.split(/[\\/]+/).filter((x) => x !== "");
  return parts.length <= 2 ? path : `…/${parts.slice(-2).join("/")}`;
}

function loadRecent(): string[] {
  try {
    const v: unknown = JSON.parse(localStorage.getItem(RECENT_KEY) ?? "[]");
    return Array.isArray(v) ? v.filter((x): x is string => typeof x === "string").slice(0, RECENT_MAX) : [];
  } catch {
    return [];
  }
}

function Highlighted({ text, at }: { text: string; at: ReadonlySet<number> }) {
  if (at.size === 0) return <>{text}</>;
  return (
    <>
      {Array.from(text).map((c, i) => (at.has(i) ? <mark key={i}>{c}</mark> : c))}
    </>
  );
}

interface DialogProps extends Props {
  recent: string[];
  remember: (id: string) => void;
  onClose: () => void;
}

/** Montée seulement quand la palette est ouverte : état neuf à chaque ouverture. */
function PaletteDialog({ project, nav, onOpenTerminal, recent, remember, onClose }: DialogProps) {
  const { t } = useTranslation();
  const { openAgent } = useNav();
  const toast = useToast();
  const uid = useId();
  const [query, setQuery] = useState<string>("");
  const [active, setActive] = useState<number>(0);
  const inputRef = useRef<HTMLInputElement>(null);
  const projects = projectsRes.use("all").data;
  const overview = missionRes.use("all").data;
  const close = onClose;

  // Ouverture : mémorise le focus, rafraîchit les agents ; fermeture : rend le focus.
  useEffect(() => {
    const previous = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    void missionRes.reload("all");
    inputRef.current?.focus();
    return () => {
      if (previous !== null && previous.isConnected) previous.focus();
    };
  }, []);

  const items = useMemo<Item[]>(() => {
    const out: Item[] = [];
    const add = (i: Item) => out.push(i);
    // Fonctions du mode Avancé : cachées des menus, toujours trouvables ici avec cette mention.
    const adv = (label: string): string => `${label} (${t("palette.advancedTag")})`;
    add({ id: "go:home", section: "go", label: t("palette.home"), icon: LayoutDashboard, run: nav.home });
    add({ id: "go:mission", section: "go", label: t("palette.mission"), shortcut: "mission", icon: LayoutGrid, keywords: "mission control agents", run: nav.mission });
    add({ id: "go:bench", section: "go", label: adv(t("palette.bench")), icon: FlaskConical, run: nav.bench });
    add({ id: "go:usage", section: "go", label: t("palette.usage"), icon: Gauge, keywords: "consommation usage economies cout tokens quota cli gaspillage waste", run: () => nav.usage() });
    for (const id of USAGE_SECTIONS) {
      add({ id: `go:usage:${id}`, section: "go", label: ((l) => (EXPERT_USAGE_SECTIONS.includes(id) ? adv(l) : l))(t("palette.usageSection", { name: t(`nav.usageSections.${id}`) })), icon: Gauge, keywords: "consommation usage", run: () => nav.usage(id) });
    }
    add({ id: "go:skills", section: "go", label: t("palette.skills"), icon: Library, keywords: "skills bibliotheque library github", run: nav.skills });
    add({ id: "go:settings", section: "go", label: t("palette.settings"), shortcut: "settings", icon: SettingsIcon, keywords: "reglages options", run: nav.settings });
    add({ id: "go:routing", section: "go", label: adv(t("palette.routing")), icon: Gauge, keywords: "routage routing modele niveau tier compact compaction", run: () => nav.settings("routing", "set-routing") });
    add({ id: "go:shortcuts", section: "go", label: t("palette.shortcuts"), shortcut: "help", icon: Keyboard, keywords: "raccourcis clavier keyboard shortcuts keys", run: () => runShortcut("help") });
    add({
      id: "go:diagnostic",
      section: "go",
      label: adv(t("palette.diagnostic")),
      icon: Stethoscope,
      keywords: "diagnostic rapport journal logs erreurs bug report",
      run: () => {
        copyDiagnostic(project?.id ?? null, "all")
          .then(() => toast.success(t("diagnostic.copied")))
          .catch((e: unknown) => toast.error(`${t("diagnostic.failed")} : ${errMsg(e)}`));
      },
    });
    for (const p of projects ?? []) {
      add({ id: `go:project:${p.id}`, section: "go", label: t("palette.openProject", { name: p.name }), hint: shortPath(p.path), icon: FolderGit2, keywords: p.name, run: () => nav.project(p.id) });
    }
    if (project !== null) {
      const pid = project.id;
      const via = (kind: "newAgent" | "bestOf" | "importTasks" | "launchReady" | "resumeAll" | "night") => () => {
        // Best-of et Nuit vivent dans Réglages > Automatisations ; les autres dans Demande.
        nav.project(pid, kind === "bestOf" || kind === "night" ? { tab: "settings", section: "auto" } : { tab: "request" });
        emitIntent({ kind, projectId: pid });
      };
      const hint = project.name;
      for (const id of PROJECT_SECTIONS) {
        add({ id: `proj:section:${id}`, section: "project", label: ((l) => (EXPERT_PROJECT_SECTIONS.includes(id) ? adv(l) : l))(t("palette.projectSetting", { name: t(`nav.sections.${id}`) })), hint, icon: SettingsIcon, keywords: "reglages projet settings", run: () => nav.project(pid, { tab: "settings", section: id }) });
      }
      add({ id: "proj:newAgent", section: "project", label: t("palette.newAgent"), hint, icon: Plus, keywords: "creer agent", run: via("newAgent") });
      add({ id: "proj:bestOf", section: "project", label: t("palette.bestOf"), hint, icon: Swords, keywords: "best of n comparer", run: via("bestOf") });
      add({ id: "proj:importTasks", section: "project", label: t("palette.importTasks"), hint, icon: FileInput, keywords: "prd graphe taches", run: via("importTasks") });
      add({ id: "proj:launchReady", section: "project", label: t("palette.launchReady"), hint, icon: Play, keywords: "lancer taches pretes", run: via("launchReady") });
      add({ id: "proj:night", section: "project", label: t("palette.night"), hint, icon: Moon, keywords: "nuit programmer file quota reset", run: via("night") });
      add({ id: "proj:resumeAll", section: "project", label: t("palette.resumeAll"), hint, icon: RotateCcw, keywords: "reprendre interrompus", run: via("resumeAll") });
      add({
        id: "proj:closeAll",
        section: "project",
        label: t("palette.closeAll"),
        hint,
        icon: Archive,
        keywords: "cloturer fermer terminer agents close",
        run: () => {
          closeRequest(pid)
            .then((r) => toast.success(closeSummary(t, r)))
            .catch((e: unknown) => toast.error(`${t("chat.requestDone.closeFailed")} : ${errMsg(e)}`));
        },
      });
    }
    const agentItems = (a: MissionAgent) => {
      const name = a.name;
      const hint = a.projectName;
      if (a.sessionId !== null) {
        const sid = a.sessionId;
        add({ id: `agent:${a.id}:terminal`, section: "agents", label: t("palette.agentTerminal", { name }), hint, icon: SquareTerminal, keywords: `terminal ouvrir ${a.projectName}`, run: () => onOpenTerminal(sid) });
        if (a.state === "running" || a.state === "waiting") {
          add({
            id: `agent:${a.id}:stop`,
            section: "agents",
            label: t("palette.agentStop", { name }),
            hint,
            icon: Square,
            keywords: `arreter stop kill ${a.projectName}`,
            run: () => {
              invoke<void>("kill_terminal", { id: sid })
                .then(() => toast.info(t("mission.stopped", { name })))
                .catch((e: unknown) => toast.error(`${t("mission.stopFailed")} : ${errMsg(e)}`));
            },
          });
        }
      }
      add({
        id: `agent:${a.id}:diff`,
        section: "agents",
        label: t("palette.agentDiff", { name }),
        hint,
        icon: GitCompare,
        keywords: `diff changements ${a.projectName}`,
        run: () => {
          openAgent(a.projectId, a.id, { tab: "diff", projectTab: "request" });
        },
      });
    };
    for (const a of overview?.agents ?? []) agentItems(a);
    const lang = (code: "fr" | "en", label: string) =>
      add({
        id: `lang:${code}`,
        section: "language",
        label: t("palette.language", { name: label }),
        icon: Globe,
        keywords: "langue language",
        run: () => {
          void updateSettings({ language: code }).catch((e: unknown) => toast.error(errMsg(e)));
        },
      });
    lang("fr", "Français");
    lang("en", "English");
    return out;
  }, [t, nav, projects, project, overview, onOpenTerminal, toast, openAgent]);

  const results = useMemo(() => {
    const q = query.trim();
    if (q === "") {
      const byId = new Map(items.map((i) => [i.id, i]));
      const rec = recent.flatMap((id) => {
        const i = byId.get(id);
        return i === undefined ? [] : [{ item: { ...i, section: "recent" as Section }, at: new Set<number>() }];
      });
      const rest = items.filter((i) => i.section !== "agents").map((item) => ({ item, at: new Set<number>() }));
      const agents = items.filter((i) => i.section === "agents").slice(0, 6).map((item) => ({ item, at: new Set<number>() }));
      return [...rec, ...rest, ...agents];
    }
    const scored: { item: Item; at: Set<number>; score: number }[] = [];
    for (const item of items) {
      const inLabel = fuzzy(q, item.label);
      const inMore = inLabel === null ? fuzzy(q, `${item.label} ${item.keywords ?? ""}`) : null;
      const m = inLabel ?? inMore;
      if (m === null) continue;
      scored.push({ item, at: new Set(inLabel === null ? [] : inLabel.at), score: m.score + (inLabel === null ? 0 : 2) });
    }
    return scored.sort((a, b) => b.score - a.score);
  }, [items, query, recent]);

  // Groupes par section, dans l'ordre fixe des sections ; l'index actif suit cet ordre.
  const grouped = useMemo(
    () =>
      SECTIONS.map((s) => ({ section: s, rows: results.filter((r) => r.item.section === s) })).filter((g) => g.rows.length > 0),
    [results],
  );
  const flat = useMemo(() => grouped.flatMap((g) => g.rows), [grouped]);
  const current = Math.min(active, Math.max(0, flat.length - 1));
  const optionId = (index: number): string => `${uid}-opt-${index}`;

  useEffect(() => {
    document.getElementById(`${uid}-opt-${current}`)?.scrollIntoView?.({ block: "nearest" });
  }, [current, flat, uid]);

  const run = (item: Item) => {
    close();
    remember(item.id);
    item.run();
  };

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      close();
    } else if (e.key === "ArrowDown") {
      e.preventDefault();
      setActive(flat.length === 0 ? 0 : (current + 1) % flat.length);
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      setActive(flat.length === 0 ? 0 : (current - 1 + flat.length) % flat.length);
    } else if (e.key === "Home" && e.target === inputRef.current && e.ctrlKey) {
      e.preventDefault();
      setActive(0);
    } else if (e.key === "Enter") {
      e.preventDefault();
      const row = flat[current];
      if (row !== undefined) run(row.item);
    } else if (e.key === "Tab") {
      // Focus piégé : le champ de recherche est le seul élément actif.
      e.preventDefault();
    }
  };

  const offsets = grouped.map((_, i) => grouped.slice(0, i).reduce((n, x) => n + x.rows.length, 0));
  return (
    <div
      className="palette-backdrop"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) close();
      }}
    >
      <div
        className="palette"
        role="dialog"
        aria-modal="true"
        aria-label={t("palette.title")}
        onKeyDown={onKeyDown}
        data-testid="palette"
      >
        <div className="palette-search">
          <Search size={16} aria-hidden="true" />
          <input
            ref={inputRef}
            type="text"
            role="combobox"
            aria-expanded="true"
            aria-controls={`${uid}-list`}
            aria-autocomplete="list"
            aria-activedescendant={flat.length === 0 ? undefined : optionId(current)}
            aria-label={t("palette.placeholder")}
            placeholder={t("palette.placeholder")}
            autoComplete="off"
            spellCheck={false}
            value={query}
            onChange={(e) => {
              setQuery(e.target.value);
              setActive(0);
            }}
            data-testid="palette-input"
          />
        </div>
        <div className="palette-list" role="listbox" id={`${uid}-list`} aria-label={t("palette.results")}>
          {flat.length === 0 && <p className="palette-empty">{t("palette.empty")}</p>}
          {grouped.map((g, gi) => (
            <div key={g.section} role="group" aria-labelledby={`${uid}-sec-${g.section}`} className="palette-group">
              <div className="palette-section" id={`${uid}-sec-${g.section}`} role="presentation">
                {g.section === "recent" && <History size={11} aria-hidden="true" />} {t(`palette.section.${g.section}`)}
              </div>
              {g.rows.map(({ item, at }, ri) => {
                const i = (offsets[gi] ?? 0) + ri;
                const Icon = item.icon;
                return (
                  <div
                    key={`${g.section}:${item.id}`}
                    id={optionId(i)}
                    role="option"
                    aria-selected={i === current}
                    className={`palette-item${i === current ? " palette-item--active" : ""}`}
                    data-testid={`palette-item-${item.id}`}
                    onMouseMove={() => i !== current && setActive(i)}
                    onClick={() => run(item)}
                  >
                    <Icon size={15} aria-hidden="true" />
                    <span className="palette-label">
                      <Highlighted text={item.label} at={at} />
                    </span>
                    {item.hint !== undefined && <span className="palette-hint mono">{item.hint}</span>}
                    {item.shortcut !== undefined && <kbd className="palette-keys">{shortcutText(item.shortcut)}</kbd>}
                  </div>
                );
              })}
            </div>
          ))}
        </div>
        <div className="palette-status sr-only" role="status" aria-live="polite">
          {t("palette.count", { count: flat.length })}
        </div>
        <div className="palette-foot" aria-hidden="true">
          <span>
            <kbd>↑</kbd> <kbd>↓</kbd> {t("palette.navigate")}
          </span>
          <span>
            <kbd>↵</kbd> {t("palette.run")}
          </span>
          <span>
            <kbd>Esc</kbd> {t("palette.close")}
          </span>
        </div>
      </div>
    </div>
  );
}

function CommandPalette(props: Props) {
  const { nav } = props;
  const [open, setOpen] = useState<boolean>(false);
  const [recent, setRecent] = useState<string[]>(loadRecent);

  // Raccourcis globaux (module shortcuts) : Ctrl+K / Ctrl+Maj+P et Ctrl+M.
  useShortcuts({
    palette: () => setOpen((v) => !v),
    mission: () => {
      setOpen(false);
      nav.mission();
    },
  });

  const remember = useCallback((id: string) => {
    setRecent((cur) => {
      const next = [id, ...cur.filter((x) => x !== id)].slice(0, RECENT_MAX);
      localStorage.setItem(RECENT_KEY, JSON.stringify(next));
      return next;
    });
  }, []);

  if (!open) return null;
  return <PaletteDialog {...props} recent={recent} remember={remember} onClose={() => setOpen(false)} />;
}

export default CommandPalette;
