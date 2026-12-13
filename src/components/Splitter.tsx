import { useCallback, useEffect, useState, type CSSProperties, type KeyboardEvent, type PointerEvent } from "react";
import "../splitter.css";

const KEY_PREFIX = "ui.panes.";
const KEY_STEP = 16;

type Bound = number | (() => number);
const resolve = (b: Bound): number => (typeof b === "function" ? b() : b);

function readStored(zone: string): number | null {
  try {
    const raw = localStorage.getItem(KEY_PREFIX + zone);
    if (raw === null) return null;
    const n = Number(raw);
    return Number.isFinite(n) ? n : null;
  } catch {
    return null;
  }
}

export interface PaneSize {
  /** Taille effective en px, bornée par la fenêtre courante. */
  size: number;
  /** Taille instantanée (pendant le glissé), sans persistance. */
  setLive: (v: number) => void;
  /** Persiste la taille. */
  commit: (v: number) => void;
  /** Revient à la taille par défaut. */
  reset: () => void;
  min: number;
  max: number;
  defaultSize: number;
}

/**
 * Taille d'un panneau en px, mémorisée sous `ui.panes.<zone>`.
 * Les bornes sont réévaluées à chaque changement de fenêtre : un panneau
 * mémorisé trop grand pour une petite fenêtre est ramené au maximum permis.
 */
export function usePaneSize(zone: string, defaultSize: number, min: number, max: Bound): PaneSize {
  const [raw, setRaw] = useState<number>(() => readStored(zone) ?? defaultSize);
  const [, setTick] = useState<number>(0);
  useEffect(() => {
    const on = () => setTick((n) => n + 1);
    window.addEventListener("resize", on);
    return () => window.removeEventListener("resize", on);
  }, []);
  const hi = Math.max(min, resolve(max));
  const clamp = useCallback((v: number) => Math.min(hi, Math.max(min, v)), [hi, min]);
  const commit = useCallback(
    (v: number) => {
      const c = clamp(v);
      setRaw(c);
      try {
        localStorage.setItem(KEY_PREFIX + zone, String(Math.round(c)));
      } catch {
        // Réglage d'affichage seulement : on continue sans mémoire.
      }
    },
    [clamp, zone],
  );
  const reset = useCallback(() => {
    setRaw(defaultSize);
    try {
      localStorage.removeItem(KEY_PREFIX + zone);
    } catch {
      // idem
    }
  }, [defaultSize, zone]);
  return { size: clamp(raw), setLive: (v) => setRaw(clamp(v)), commit, reset, min, max: hi, defaultSize };
}

interface Props {
  pane: PaneSize;
  /** "vertical" : poignée verticale, change une largeur. "horizontal" : change une hauteur. */
  orientation: "vertical" | "horizontal";
  /** Le panneau grandit quand la souris va vers la gauche ou le haut (poignée sur son bord avant). */
  reverse?: boolean;
  label: string;
  /** Appelée avec la taille brute avant bornage, pour un éventuel repli. */
  transform?: (v: number, prev: number) => number;
  className?: string;
  style?: CSSProperties;
}

/** Poignée de redimensionnement : pointeur, clavier, double-clic. */
export default function Splitter({ pane, orientation, reverse = false, label, transform, className, style }: Props) {
  const vertical = orientation === "vertical";
  const sign = reverse ? -1 : 1;
  const apply = (v: number, prev: number): number => (transform === undefined ? v : transform(v, prev));

  const onPointerDown = (e: PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0) return;
    e.preventDefault();
    const el = e.currentTarget;
    el.setPointerCapture(e.pointerId);
    const start = vertical ? e.clientX : e.clientY;
    const startSize = pane.size;
    const overlay = document.createElement("div");
    overlay.className = "splitter-overlay";
    overlay.style.cursor = vertical ? "col-resize" : "row-resize";
    document.body.appendChild(overlay);
    document.body.classList.add("splitter-dragging");
    el.dataset.active = "1";
    let last = startSize;
    const move = (ev: globalThis.PointerEvent) => {
      const d = ((vertical ? ev.clientX : ev.clientY) - start) * sign;
      last = apply(startSize + d, last);
      pane.setLive(last);
    };
    const end = () => {
      el.removeEventListener("pointermove", move);
      el.removeEventListener("pointerup", end);
      el.removeEventListener("pointercancel", end);
      overlay.remove();
      document.body.classList.remove("splitter-dragging");
      delete el.dataset.active;
      pane.commit(last);
    };
    el.addEventListener("pointermove", move);
    el.addEventListener("pointerup", end);
    el.addEventListener("pointercancel", end);
  };

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    const inc = vertical ? "ArrowRight" : "ArrowDown";
    const dec = vertical ? "ArrowLeft" : "ArrowUp";
    let delta: number;
    if (e.key === inc) delta = KEY_STEP * sign;
    else if (e.key === dec) delta = -KEY_STEP * sign;
    else if (e.key === "Home") {
      e.preventDefault();
      pane.commit(apply(pane.min, pane.size));
      return;
    } else if (e.key === "End") {
      e.preventDefault();
      pane.commit(pane.max);
      return;
    } else return;
    e.preventDefault();
    pane.commit(apply(pane.size + delta, pane.size));
  };

  return (
    <div
      className={`splitter splitter--${orientation}${reverse ? " splitter--reverse" : ""}${className === undefined ? "" : ` ${className}`}`}
      role="separator"
      aria-orientation={vertical ? "vertical" : "horizontal"}
      aria-label={label}
      aria-valuenow={Math.round(pane.size)}
      aria-valuemin={pane.min}
      aria-valuemax={Math.round(pane.max)}
      style={style}
      tabIndex={0}
      onPointerDown={onPointerDown}
      onKeyDown={onKeyDown}
      onDoubleClick={pane.reset}
    />
  );
}
