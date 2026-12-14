import { useEffect, useRef } from "react";

/** Raccourcis clavier globaux : une table, un seul écouteur (en capture, le terminal ne les avale pas). */
export type ShortcutId =
  | "palette"
  | "mission"
  | "closeTab"
  | "nextTab"
  | "prevTab"
  | "toggleTerminal"
  | "toggleSidebar"
  | "focusChat"
  | "projectTab"
  | "prevProject"
  | "nextProject"
  | "settings"
  | "help";

interface Combo {
  /** Valeur de `KeyboardEvent.key` (minuscules), ou « digit » pour 1…9. */
  key: string;
  /** Touche physique de repli (claviers où `key` varie). */
  code?: string;
  /** Faux (défaut) : Maj interdit ; « any » : indifférent. */
  shift?: boolean | "any";
  /** Faux : sans Ctrl/Cmd (ex. Alt+flèche). Vrai par défaut. */
  mod?: boolean;
  alt?: boolean;
  /** Libellé de la touche principale. */
  label: string;
}

export interface ShortcutDef {
  id: ShortcutId;
  labelKey: `shortcuts.items.${ShortcutId}`;
  combos: Combo[];
}

export const SHORTCUTS: readonly ShortcutDef[] = [
  { id: "palette", labelKey: "shortcuts.items.palette", combos: [{ key: "k", label: "K" }, { key: "p", shift: true, label: "P" }] },
  { id: "mission", labelKey: "shortcuts.items.mission", combos: [{ key: "m", label: "M" }] },
  { id: "closeTab", labelKey: "shortcuts.items.closeTab", combos: [{ key: "w", label: "W" }] },
  { id: "nextTab", labelKey: "shortcuts.items.nextTab", combos: [{ key: "tab", label: "Tab" }] },
  { id: "prevTab", labelKey: "shortcuts.items.prevTab", combos: [{ key: "tab", shift: true, label: "Tab" }] },
  {
    id: "toggleTerminal",
    labelKey: "shortcuts.items.toggleTerminal",
    combos: [{ key: "`", code: "Backquote", shift: "any", label: "`" }, { key: "j", label: "J" }],
  },
  { id: "toggleSidebar", labelKey: "shortcuts.items.toggleSidebar", combos: [{ key: "b", label: "B" }] },
  { id: "focusChat", labelKey: "shortcuts.items.focusChat", combos: [{ key: "l", label: "L" }] },
  { id: "projectTab", labelKey: "shortcuts.items.projectTab", combos: [{ key: "digit", shift: "any", label: "1…9" }] },
  { id: "prevProject", labelKey: "shortcuts.items.prevProject", combos: [{ key: "arrowup", mod: false, alt: true, label: "↑" }] },
  { id: "nextProject", labelKey: "shortcuts.items.nextProject", combos: [{ key: "arrowdown", mod: false, alt: true, label: "↓" }] },
  { id: "settings", labelKey: "shortcuts.items.settings", combos: [{ key: ",", code: "Comma", shift: "any", label: "," }] },
  { id: "help", labelKey: "shortcuts.items.help", combos: [{ key: "/", code: "Slash", shift: "any", label: "/" }] },
];

/** Retourne `false` si le raccourci n'a pas de sens ici : l'événement suit alors son cours. */
export type ShortcutHandler = (e: KeyboardEvent) => boolean | void;

const IS_MAC = typeof navigator !== "undefined" && /Mac/i.test(navigator.platform);

/** Touches à afficher pour une combinaison, ex. `["Ctrl", "Shift", "P"]`. */
export function comboKeys(c: Combo): string[] {
  const out: string[] = [];
  if (c.mod !== false) out.push(IS_MAC ? "⌘" : "Ctrl");
  if (c.alt === true) out.push(IS_MAC ? "⌥" : "Alt");
  if (c.shift === true) out.push(IS_MAC ? "⇧" : "Shift");
  out.push(c.label);
  return out;
}

/** Première combinaison d'un raccourci, en texte (« Ctrl+K »). */
export function shortcutText(id: ShortcutId): string | undefined {
  const c = SHORTCUTS.find((s) => s.id === id)?.combos[0];
  return c === undefined ? undefined : comboKeys(c).join("+");
}

function matches(c: Combo, e: KeyboardEvent): boolean {
  const mod = e.ctrlKey || e.metaKey;
  if ((c.mod !== false) !== mod) return false;
  if ((c.alt === true) !== e.altKey) return false;
  if (c.shift !== "any" && (c.shift === true) !== e.shiftKey) return false;
  if (c.key === "digit") return /^(Digit|Numpad)[1-9]$/.test(e.code) || /^[1-9]$/.test(e.key);
  return e.key.toLowerCase() === c.key || (c.code !== undefined && e.code === c.code);
}

const handlers = new Map<ShortcutId, ShortcutHandler[]>();
/** Ouverts par-dessus l'écran : seuls ces raccourcis restent actifs. */
const WHILE_MODAL: readonly ShortcutId[] = ["palette", "mission", "help"];
let installed = false;

function onKey(e: KeyboardEvent): void {
  if (e.isComposing) return;
  const modal = document.querySelector('[aria-modal="true"]') !== null;
  for (const def of SHORTCUTS) {
    if (!def.combos.some((c) => matches(c, e))) continue;
    if (modal && !WHILE_MODAL.includes(def.id)) continue;
    const list = handlers.get(def.id);
    const handler = list?.[list.length - 1];
    if (handler === undefined || handler(e) === false) continue;
    e.preventDefault();
    e.stopPropagation();
    return;
  }
}

/** Déclare le comportement d'un raccourci ; le dernier déclaré l'emporte. Retourne la désinscription. */
export function registerShortcut(id: ShortcutId, handler: ShortcutHandler): () => void {
  if (!installed) {
    installed = true;
    window.addEventListener("keydown", onKey, true);
  }
  handlers.set(id, [...(handlers.get(id) ?? []), handler]);
  return () => {
    const rest = (handlers.get(id) ?? []).filter((h) => h !== handler);
    if (rest.length === 0) handlers.delete(id);
    else handlers.set(id, rest);
  };
}

/** Exécute un raccourci sans passer par le clavier (palette). */
export function runShortcut(id: ShortcutId): void {
  const list = handlers.get(id);
  list?.[list.length - 1]?.(new KeyboardEvent("keydown"));
}

/** Branche les gestionnaires d'un composant ; ils sont lus à jour à chaque frappe. */
export function useShortcuts(map: Partial<Record<ShortcutId, ShortcutHandler>>): void {
  const ref = useRef(map);
  useEffect(() => {
    ref.current = map;
  });
  const ids = (Object.keys(map) as ShortcutId[]).sort().join(",");
  useEffect(() => {
    const offs = (ids === "" ? [] : (ids.split(",") as ShortcutId[])).map((id) =>
      registerShortcut(id, (e) => {
        const h = ref.current[id];
        return h === undefined ? false : h(e);
      }),
    );
    return () => offs.forEach((off) => off());
  }, [ids]);
}
