import { useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore, type KeyboardEvent, type MouseEvent } from "react";
import { createPortal } from "react-dom";

export type MenuItem =
  | {
      kind?: "item";
      id: string;
      label: string;
      shortcut?: string;
      danger?: boolean;
      disabled?: boolean;
      onSelect: () => void | Promise<void>;
    }
  | { kind: "separator"; id?: string }
  | { kind: "submenu"; id: string; label: string; disabled?: boolean; items: MenuItem[] };

interface Open {
  x: number;
  y: number;
  items: MenuItem[];
  origin: HTMLElement | null;
}

let current: Open | null = null;
const listeners = new Set<() => void>();

function setCurrent(next: Open | null): void {
  current = next;
  listeners.forEach((l) => l());
}

export function closeContextMenu(): void {
  const origin = current?.origin ?? null;
  if (current === null) return;
  setCurrent(null);
  origin?.focus?.();
}

/** Ouvre le menu à une position d'écran. `origin` récupère le focus à la fermeture. */
export function openContextMenu(at: { x: number; y: number }, items: MenuItem[], origin: HTMLElement | null = null): void {
  const usable = items.filter((i) => i.kind !== "submenu" || i.items.length > 0);
  if (usable.length === 0) return;
  setCurrent({ x: at.x, y: at.y, items: usable, origin });
}

/**
 * Propriétés à poser sur un élément : clic droit, touche Menu ou Maj+F10 ouvrent le menu.
 * Les items sont calculés à l'ouverture.
 */
export function ctxProps(getItems: () => MenuItem[]): {
  onContextMenu: (e: MouseEvent<HTMLElement>) => void;
  onKeyDown: (e: KeyboardEvent<HTMLElement>) => void;
  "data-ctx": string;
} {
  return {
    "data-ctx": "",
    onContextMenu: (e) => {
      e.preventDefault();
      e.stopPropagation();
      openContextMenu({ x: e.clientX, y: e.clientY }, getItems(), e.currentTarget);
    },
    onKeyDown: (e) => {
      if (e.target !== e.currentTarget && !(e.target instanceof HTMLElement && e.target.parentElement === e.currentTarget)) {
        // Le menu clavier ne s'ouvre que depuis l'élément (ou son enfant direct).
        if (!(e.key === "ContextMenu" || (e.shiftKey && e.key === "F10"))) return;
      }
      if (e.key === "ContextMenu" || (e.shiftKey && e.key === "F10")) {
        e.preventDefault();
        e.stopPropagation();
        const r = e.currentTarget.getBoundingClientRect();
        openContextMenu({ x: r.left + 12, y: r.bottom - 4 }, getItems(), e.currentTarget);
      }
    },
  };
}

function MenuList({ items, onClose, level }: { items: MenuItem[]; onClose: () => void; level: number }) {
  const ref = useRef<HTMLDivElement>(null);
  const [sub, setSub] = useState<string | null>(null);
  const actionable = items.filter((i) => i.kind !== "separator" && i.disabled !== true);
  const [focusId, setFocusId] = useState<string | null>(null);

  useEffect(() => {
    if (level === 0) ref.current?.focus();
  }, [level]);

  const move = (delta: number) => {
    if (actionable.length === 0) return;
    const idx = actionable.findIndex((i) => i.id === focusId);
    const next = actionable[(idx + delta + actionable.length) % actionable.length];
    setFocusId(next?.id ?? null);
  };

  const run = (it: MenuItem) => {
    if (it.kind === "separator") return;
    if (it.kind === "submenu") {
      setSub(it.id);
      return;
    }
    onClose();
    void it.onSelect();
  };

  const onKey = (e: KeyboardEvent<HTMLDivElement>) => {
    const focused = items.find((i) => i.kind !== "separator" && i.id === focusId);
    switch (e.key) {
      case "ArrowDown":
        move(1);
        break;
      case "ArrowUp":
        move(-1);
        break;
      case "Home":
        setFocusId(actionable[0]?.id ?? null);
        break;
      case "End":
        setFocusId(actionable[actionable.length - 1]?.id ?? null);
        break;
      case "Enter":
      case " ":
        if (focused !== undefined) run(focused);
        break;
      case "ArrowRight":
        if (focused?.kind === "submenu") setSub(focused.id);
        break;
      case "ArrowLeft":
        if (sub !== null) setSub(null);
        else if (level > 0) return;
        break;
      case "Escape":
      case "Tab":
        e.preventDefault();
        e.stopPropagation();
        onClose();
        return;
      default: {
        if (e.key.length === 1 && !e.ctrlKey && !e.metaKey) {
          const k = e.key.toLowerCase();
          const hit = actionable.find((i) => i.kind !== "separator" && "label" in i && i.label.toLowerCase().startsWith(k));
          if (hit !== undefined) setFocusId(hit.id ?? null);
        }
        return;
      }
    }
    e.preventDefault();
    e.stopPropagation();
  };

  return (
    <div ref={ref} className="ctx-menu__list" role="menu" tabIndex={-1} onKeyDown={onKey}>
      {items.map((it, n) => {
        if (it.kind === "separator") return <div key={it.id ?? `sep-${n}`} className="ctx-menu__sep" role="separator" />;
        const isSub = it.kind === "submenu";
        const disabled = it.disabled === true;
        return (
          <div key={it.id} className="ctx-menu__row">
            <button
              type="button"
              role="menuitem"
              className={`ctx-menu__item${it.kind !== "submenu" && it.danger === true ? " ctx-menu__item--danger" : ""}${focusId === it.id ? " is-focus" : ""}`}
              aria-disabled={disabled}
              aria-haspopup={isSub ? "menu" : undefined}
              aria-expanded={isSub ? sub === it.id : undefined}
              tabIndex={focusId === it.id ? 0 : -1}
              onMouseDown={(e) => e.preventDefault()}
              onMouseEnter={() => {
                if (!disabled) setFocusId(it.id);
                setSub(isSub && !disabled ? it.id : null);
              }}
              onClick={() => {
                if (!disabled) run(it);
              }}
            >
              <span className="ctx-menu__label">{it.label}</span>
              {it.kind !== "submenu" && it.shortcut !== undefined && <kbd className="ctx-menu__kbd">{it.shortcut}</kbd>}
              {isSub && <span aria-hidden="true">›</span>}
            </button>
            {isSub && sub === it.id && (
              <div className="ctx-menu__sub">
                <MenuList items={it.items} onClose={onClose} level={level + 1} />
              </div>
            )}
          </div>
        );
      })}
    </div>
  );
}

/** À monter une seule fois, à la racine de l'application. */
export function ContextMenuHost() {
  const open = useSyncExternalStore(
    (cb) => {
      listeners.add(cb);
      return () => listeners.delete(cb);
    },
    () => current,
  );
  const boxRef = useRef<HTMLDivElement>(null);

  // Recale le menu dans la fenêtre une fois sa taille connue.
  useLayoutEffect(() => {
    const box = boxRef.current;
    if (open === null || box === null) return;
    box.style.left = `${Math.max(4, Math.min(open.x, window.innerWidth - box.offsetWidth - 4))}px`;
    box.style.top = `${Math.max(4, Math.min(open.y, window.innerHeight - box.offsetHeight - 4))}px`;
    box.style.visibility = "visible";
  }, [open]);

  useEffect(() => {
    if (open === null) return;
    const away = (e: Event) => {
      if (e.target instanceof Element && e.target.closest(".ctx-menu")) return;
      setCurrent(null);
    };
    const events = ["mousedown", "wheel", "blur", "resize"] as const;
    for (const ev of events) window.addEventListener(ev, away, true);
    return () => {
      for (const ev of events) window.removeEventListener(ev, away, true);
    };
  }, [open]);

  if (open === null) return null;
  return createPortal(
    <div
      ref={boxRef}
      className="ctx-menu"
      style={{ left: open.x, top: open.y, visibility: "hidden" }}
    >
      <MenuList items={open.items} onClose={closeContextMenu} level={0} />
    </div>,
    document.body,
  );
}
