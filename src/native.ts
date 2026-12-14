import i18n from "i18next";
import { openUrl } from "@tauri-apps/plugin-opener";

/** Comportements « vraie app » : pas de menu de navigateur, d'infobulle native ni de raccourcis web. */

export interface TerminalApi {
  getSelection: () => string;
  paste: (text: string) => void;
  selectAll: () => void;
}

const terminals = new WeakMap<HTMLElement, TerminalApi>();

/** Enregistre un terminal pour son menu contextuel (Copier / Coller). */
export function registerTerminal(el: HTMLElement, api: TerminalApi): () => void {
  terminals.set(el, api);
  return () => terminals.delete(el);
}

const TIP_DELAY = 400;

function installTooltips(): void {
  const tip = document.createElement("div");
  tip.className = "app-tip";
  tip.setAttribute("role", "tooltip");
  tip.hidden = true;
  document.body.appendChild(tip);
  let timer = 0;
  let current: HTMLElement | null = null;

  const hide = () => {
    window.clearTimeout(timer);
    tip.hidden = true;
    current = null;
  };
  const show = (el: HTMLElement, text: string) => {
    tip.textContent = text;
    tip.hidden = false;
    const r = el.getBoundingClientRect();
    const w = tip.offsetWidth;
    const h = tip.offsetHeight;
    const gap = 8;
    const below = r.bottom + gap + h <= window.innerHeight - 4;
    const top = below ? r.bottom + gap : Math.max(4, r.top - gap - h);
    const left = Math.min(Math.max(4, r.left + r.width / 2 - w / 2), window.innerWidth - w - 4);
    tip.style.top = `${top}px`;
    tip.style.left = `${left}px`;
  };

  document.addEventListener(
    "mouseover",
    (e) => {
      const target = e.target instanceof Element ? e.target.closest<HTMLElement>("[title], [data-tip]") : null;
      if (target === current) return;
      hide();
      if (!target) return;
      const native = target.getAttribute("title");
      if (native !== null) {
        // On retire l'infobulle native ; le libellé reste accessible pour les boutons-icônes.
        target.removeAttribute("title");
        target.setAttribute("data-tip", native);
        if (!target.hasAttribute("aria-label") && !(target.textContent ?? "").trim()) {
          target.setAttribute("aria-label", native);
        }
      }
      const text = target.getAttribute("data-tip");
      if (!text) return;
      current = target;
      timer = window.setTimeout(() => show(target, text), TIP_DELAY);
    },
    true,
  );
  for (const ev of ["mousedown", "keydown", "wheel", "blur"] as const) {
    window.addEventListener(ev, hide, true);
  }
  document.addEventListener("mouseleave", hide);
}

function closeMenu(): void {
  document.querySelectorAll(".app-ctx").forEach((n) => n.remove());
}

type Item = { label: string; action: () => void; enabled: boolean };

function showMenu(x: number, y: number, items: Item[]): void {
  closeMenu();
  const menu = document.createElement("div");
  menu.className = "app-ctx";
  menu.setAttribute("role", "menu");
  for (const it of items) {
    const b = document.createElement("button");
    b.type = "button";
    b.setAttribute("role", "menuitem");
    b.textContent = it.label;
    b.disabled = !it.enabled;
    b.addEventListener("mousedown", (e) => e.preventDefault());
    b.addEventListener("click", () => {
      closeMenu();
      it.action();
    });
    menu.appendChild(b);
  }
  document.body.appendChild(menu);
  menu.style.left = `${Math.max(4, Math.min(x, window.innerWidth - menu.offsetWidth - 4))}px`;
  menu.style.top = `${Math.max(4, Math.min(y, window.innerHeight - menu.offsetHeight - 4))}px`;
}

function readClipboard(): Promise<string> {
  return navigator.clipboard.readText().catch(() => "");
}

function installContextMenu(): void {
  document.addEventListener("contextmenu", (e) => {
    // Un menu React (ContextMenu.tsx) a déjà pris la main.
    if (e.defaultPrevented) return;
    e.preventDefault();
    const target = e.target instanceof HTMLElement ? e.target : null;
    if (!target) return;
    const t = (k: "ctx.cut" | "ctx.copy" | "ctx.paste" | "ctx.selectAll"): string => i18n.t(k);

    const host = target.closest<HTMLElement>(".xterm-host");
    const term = host ? terminals.get(host) : undefined;
    if (term) {
      const sel = term.getSelection();
      showMenu(e.clientX, e.clientY, [
        { label: t("ctx.copy"), enabled: sel !== "", action: () => void navigator.clipboard.writeText(sel) },
        { label: t("ctx.paste"), enabled: true, action: () => void readClipboard().then((s) => s && term.paste(s)) },
        { label: t("ctx.selectAll"), enabled: true, action: () => term.selectAll() },
      ]);
      return;
    }

    const field = target.closest<HTMLElement>("input, textarea, [contenteditable='true'], [contenteditable='']");
    if (!field) return;
    const isText =
      !(field instanceof HTMLInputElement) ||
      ["text", "search", "url", "email", "password", "tel", "number", ""].includes(field.type);
    if (!isText) return;
    const editable = !(field as HTMLInputElement).readOnly && !(field as HTMLInputElement).disabled;
    field.focus();
    const hasSel =
      field instanceof HTMLInputElement || field instanceof HTMLTextAreaElement
        ? field.selectionStart !== field.selectionEnd
        : (window.getSelection()?.toString() ?? "") !== "";
    const isPassword = field instanceof HTMLInputElement && field.type === "password";
    showMenu(e.clientX, e.clientY, [
      { label: t("ctx.cut"), enabled: editable && hasSel && !isPassword, action: () => void document.execCommand("cut") },
      { label: t("ctx.copy"), enabled: hasSel && !isPassword, action: () => void document.execCommand("copy") },
      {
        label: t("ctx.paste"),
        enabled: editable,
        action: () => void readClipboard().then((s) => s && document.execCommand("insertText", false, s)),
      },
      {
        label: t("ctx.selectAll"),
        enabled: true,
        action: () => {
          if (field instanceof HTMLInputElement || field instanceof HTMLTextAreaElement) field.select();
          else document.execCommand("selectAll");
        },
      },
    ]);
  });
  for (const ev of ["mousedown", "keydown", "wheel", "blur", "resize"] as const) {
    window.addEventListener(ev, (e) => {
      if (e.target instanceof Element && e.target.closest(".app-ctx")) return;
      closeMenu();
    }, true);
  }
}

function installKeys(): void {
  window.addEventListener(
    "keydown",
    (e) => {
      const mod = e.ctrlKey || e.metaKey;
      const k = e.key.toLowerCase();
      const blocked =
        e.key === "F5" ||
        e.key === "F3" ||
        e.key === "F7" ||
        (mod && k === "r") ||
        (mod && !e.shiftKey && (k === "p" || k === "f" || k === "u" || k === "s" || k === "g")) ||
        (mod && (e.key === "+" || e.key === "-" || e.key === "=" || e.key === "0"));
      if (blocked) e.preventDefault();
    },
    true,
  );
  window.addEventListener(
    "wheel",
    (e) => {
      if (e.ctrlKey) e.preventDefault();
    },
    { passive: false, capture: true },
  );
}

function installLinksAndDrag(): void {
  document.addEventListener("dragstart", (e) => {
    if (!(e.target instanceof HTMLElement && e.target.closest("[draggable='true']"))) e.preventDefault();
  });
  // Les liens externes s'ouvrent dans le navigateur par défaut, jamais dans la fenêtre.
  document.addEventListener("click", (e) => {
    if (e.defaultPrevented || !(e.target instanceof Element)) return;
    const a = e.target.closest<HTMLAnchorElement>("a[href]");
    if (!a) return;
    const href = a.getAttribute("href") ?? "";
    e.preventDefault();
    if (/^(https?|mailto):/i.test(href)) void openUrl(href).catch(() => undefined);
  });
  window.addEventListener("auxclick", (e) => {
    if (e.button === 1) e.preventDefault();
  });
}

export function installNative(): void {
  installTooltips();
  installContextMenu();
  installKeys();
  installLinksAndDrag();
}
