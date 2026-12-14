import { useCallback, useEffect, useLayoutEffect, useRef, useState, type PointerEvent as ReactPointerEvent, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Maximize2, Minus, Plus } from "lucide-react";

export const MIN_ZOOM = 0.2;
export const MAX_ZOOM = 2;
const STEP = 1.2;
const FIT_PAD = 24;
const MM_W = 176;
const MM_H = 108;
/** Au-delà de ce déplacement (px), un appui est un glissé et non un clic. */
const DRAG_THRESHOLD = 3;
/** Éléments sur lesquels un glissé ne déplace pas le fond (sauf barre d'espace). */
const INTERACTIVE = "button, a, input, textarea, select, .xedge-hit, [data-nopan]";

export interface View {
  x: number;
  y: number;
  k: number;
}

export interface MiniRect {
  id: number | string;
  x: number;
  y: number;
  w: number;
  h: number;
}

interface Props {
  /** Clé de mémorisation (un cadre par projet). */
  storageKey: string;
  /** Taille du contenu, en pixels non zoomés. */
  width: number;
  height: number;
  /** Faux tant que le contenu n'est pas prêt : pas de recadrage automatique. */
  ready: boolean;
  /** Rectangles du contenu pour la mini-carte. */
  rects: MiniRect[];
  label: string;
  /** Zoom minimal de l'ajustement automatique (le contenu défile au-delà). */
  fitFloor?: number;
  children: ReactNode;
}

const clamp = (v: number, lo: number, hi: number): number => Math.min(hi, Math.max(lo, v));

function loadView(key: string): View | null {
  try {
    const raw = localStorage.getItem(key);
    if (raw === null) return null;
    const v = JSON.parse(raw) as Partial<View>;
    if (typeof v.x === "number" && typeof v.y === "number" && typeof v.k === "number" && [v.x, v.y, v.k].every(Number.isFinite)) {
      return { x: v.x, y: v.y, k: clamp(v.k, MIN_ZOOM, MAX_ZOOM) };
    }
  } catch {
    // Valeur illisible : on recadre.
  }
  return null;
}

/** Zoom et position qui font tenir tout le contenu dans le cadre (jamais plus de 100 %). */
export function fitView(fw: number, fh: number, cw: number, ch: number, floor = MIN_ZOOM): View {
  const k = clamp(Math.min((fw - FIT_PAD) / cw, (fh - FIT_PAD) / ch, 1), floor, MAX_ZOOM);
  // Contenu plus grand que le cadre (plancher atteint) : on cale en haut à gauche, on défile pour le reste.
  const x = cw * k > fw ? FIT_PAD / 2 : Math.round((fw - cw * k) / 2);
  const y = ch * k > fh ? FIT_PAD / 2 : Math.round((fh - ch * k) / 2);
  return { k, x, y };
}

/**
 * Canevas navigable : transformations CSS sur un conteneur. Glisser sur le fond
 * (ou barre d'espace maintenue) déplace, la molette, Ctrl+molette et le pincement
 * zooment autour du curseur, entre 20 % et 200 %.
 */
function GraphCanvas({ storageKey, width, height, ready, rects, label, fitFloor = MIN_ZOOM, children }: Props) {
  const fitFloorRef = useRef(fitFloor);
  useEffect(() => {
    fitFloorRef.current = fitFloor;
  }, [fitFloor]);
  const { t } = useTranslation();
  const frameRef = useRef<HTMLDivElement | null>(null);
  const [view, setView] = useState<View>({ x: 0, y: 0, k: 1 });
  const viewRef = useRef<View>(view);
  const [size, setSize] = useState({ w: 0, h: 0 });
  const sizeRef = useRef(size);
  const [smooth, setSmooth] = useState(false);
  const [spaceDown, setSpaceDown] = useState(false);
  const [dragging, setDragging] = useState(false);
  const spaceRef = useRef(false);
  const hoverRef = useRef(false);
  const dragRef = useRef<{ sx: number; sy: number; vx: number; vy: number; moved: boolean } | null>(null);
  const movedRef = useRef(false);
  // Ajustement d'état pendant le rendu : position mémorisée au changement de projet, sinon recadrage une fois.
  const [initKey, setInitKey] = useState<string | null>(null);
  const [fittedFor, setFittedFor] = useState<string | null>(null);
  // Tant que l'utilisateur n'a rien déplacé ni zoomé, le cadrage suit la taille du contenu
  // (les cartes grandissent quand leurs données arrivent).
  const [auto, setAuto] = useState(false);
  if (initKey !== storageKey) {
    setInitKey(storageKey);
    const saved = loadView(storageKey);
    setFittedFor(saved === null ? null : storageKey);
    if (saved !== null) setView(saved);
  } else if (fittedFor !== storageKey && ready && size.w > 0 && size.h > 0 && width > 0) {
    setFittedFor(storageKey);
    setAuto(true);
    setView(fitView(size.w, size.h, width, height, fitFloor));
  } else if (auto && fittedFor === storageKey && ready && size.w > 0 && width > 0) {
    // Contenu ou cadre redimensionné avant toute action de l'utilisateur : on recadre.
    const v = fitView(size.w, size.h, width, height, fitFloor);
    if (v.k !== view.k || v.x !== view.x || v.y !== view.y) setView(v);
  }
  const contentRef = useRef({ width, height });
  useEffect(() => {
    contentRef.current = { width, height };
  }, [width, height]);
  useEffect(() => {
    viewRef.current = view;
  }, [view]);

  const apply = useCallback((v: View, animate: boolean) => {
    viewRef.current = v;
    setAuto(false);
    setSmooth(animate);
    setView(v);
  }, []);

  // Taille du cadre.
  useLayoutEffect(() => {
    const el = frameRef.current;
    if (el === null) return;
    const measure = () => {
      const s = { w: el.clientWidth, h: el.clientHeight };
      sizeRef.current = s;
      setSize(s);
    };
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  // Une position mémorisée qui ne montre aucun nœud (id de projet réutilisé, démo
  // relancée) est abandonnée : un seul contrôle par cadre, une fois le contenu prêt.
  const checkedRef = useRef<string | null>(null);
  useEffect(() => {
    if (!ready || fittedFor !== storageKey || checkedRef.current === storageKey) return;
    if (size.w === 0 || size.h === 0 || rects.length === 0) return;
    checkedRef.current = storageKey;
    const { x, y, k } = viewRef.current;
    const seen = rects.filter(
      (r) => r.x * k + x < size.w && (r.x + r.w) * k + x > 0 && r.y * k + y < size.h && (r.y + r.h) * k + y > 0,
    ).length;
    if (seen * 2 < rects.length) apply(fitView(size.w, size.h, width, height, fitFloor), false);
  }, [ready, fittedFor, storageKey, size, rects, width, height, fitFloor, apply]);

  // Mémorisation (après un court silence, jamais avant le premier calage).
  useEffect(() => {
    if (fittedFor !== storageKey) return;
    const id = window.setTimeout(() => {
      try {
        localStorage.setItem(storageKey, JSON.stringify(view));
      } catch {
        // Stockage indisponible : la position n'est pas gardée.
      }
    }, 250);
    return () => window.clearTimeout(id);
  }, [view, storageKey, fittedFor]);

  const zoomAt = useCallback(
    (px: number, py: number, nextK: number, animate: boolean) => {
      const v = viewRef.current;
      const k = clamp(nextK, MIN_ZOOM, MAX_ZOOM);
      if (k === v.k) return;
      const r = k / v.k;
      apply({ k, x: px - (px - v.x) * r, y: py - (py - v.y) * r }, animate);
    },
    [apply],
  );

  // Molette : écouteur natif non passif pour pouvoir bloquer le défilement de la page.
  useEffect(() => {
    const el = frameRef.current;
    if (el === null) return;
    const onWheel = (e: WheelEvent) => {
      e.preventDefault();
      const rect = el.getBoundingClientRect();
      const unit = e.deltaMode === 1 ? 16 : e.deltaMode === 2 ? 100 : 1;
      // Le pincement d'un pavé tactile arrive en Ctrl+molette, avec de petits deltas.
      const speed = e.ctrlKey ? 0.01 : 0.0018;
      zoomAt(e.clientX - rect.left, e.clientY - rect.top, viewRef.current.k * Math.exp(-e.deltaY * unit * speed), false);
    };
    el.addEventListener("wheel", onWheel, { passive: false });
    return () => el.removeEventListener("wheel", onWheel);
  }, [zoomAt]);

  // Barre d'espace maintenue : le glissé déplace même sur un nœud.
  useEffect(() => {
    const typing = (e: KeyboardEvent): boolean => {
      const el = e.target;
      return el instanceof HTMLElement && (el.isContentEditable || el.tagName === "INPUT" || el.tagName === "TEXTAREA" || el.tagName === "SELECT");
    };
    const relevant = (e: KeyboardEvent): boolean =>
      e.code === "Space" && !typing(e) && (hoverRef.current || frameRef.current?.contains(document.activeElement) === true);
    const down = (e: KeyboardEvent) => {
      if (!relevant(e)) return;
      e.preventDefault();
      spaceRef.current = true;
      setSpaceDown(true);
    };
    const up = (e: KeyboardEvent) => {
      if (e.code !== "Space") return;
      // Évite le clic de la barre d'espace sur un bouton resté au focus.
      if (spaceRef.current) e.preventDefault();
      spaceRef.current = false;
      setSpaceDown(false);
    };
    const blur = () => {
      spaceRef.current = false;
      setSpaceDown(false);
    };
    window.addEventListener("keydown", down);
    window.addEventListener("keyup", up);
    window.addEventListener("blur", blur);
    return () => {
      window.removeEventListener("keydown", down);
      window.removeEventListener("keyup", up);
      window.removeEventListener("blur", blur);
    };
  }, []);

  const onPointerDown = (e: ReactPointerEvent<HTMLDivElement>) => {
    if (e.button !== 0) return;
    const target = e.target as HTMLElement;
    if (target.closest("[data-graph-ui]") !== null) return;
    if (!spaceRef.current && target.closest(INTERACTIVE) !== null) return;
    const v = viewRef.current;
    dragRef.current = { sx: e.clientX, sy: e.clientY, vx: v.x, vy: v.y, moved: false };
    movedRef.current = false;
    e.currentTarget.setPointerCapture(e.pointerId);
    setDragging(true);
  };
  const onPointerMove = (e: ReactPointerEvent<HTMLDivElement>) => {
    const d = dragRef.current;
    if (d === null) return;
    const dx = e.clientX - d.sx;
    const dy = e.clientY - d.sy;
    if (!d.moved && Math.hypot(dx, dy) < DRAG_THRESHOLD) return;
    d.moved = true;
    movedRef.current = true;
    apply({ ...viewRef.current, x: d.vx + dx, y: d.vy + dy }, false);
  };
  const endDrag = (e: ReactPointerEvent<HTMLDivElement>) => {
    if (dragRef.current === null) return;
    dragRef.current = null;
    setDragging(false);
    if (e.currentTarget.hasPointerCapture(e.pointerId)) e.currentTarget.releasePointerCapture(e.pointerId);
  };
  // Un glissé qui finit sur un nœud ne doit pas l'ouvrir.
  const onClickCapture = (e: React.MouseEvent) => {
    if (movedRef.current) {
      e.stopPropagation();
      e.preventDefault();
      movedRef.current = false;
    }
  };

  const onKeyDown = (e: React.KeyboardEvent<HTMLDivElement>) => {
    if (e.target !== e.currentTarget) return;
    const s = sizeRef.current;
    if (e.key === "+" || e.key === "=") zoomAt(s.w / 2, s.h / 2, viewRef.current.k * STEP, true);
    else if (e.key === "-") zoomAt(s.w / 2, s.h / 2, viewRef.current.k / STEP, true);
    else if (e.key === "0") reset();
    else if (e.key === "f" || e.key === "F") fit();
    else return;
    e.preventDefault();
  };

  const fit = () => {
    const s = sizeRef.current;
    const c = contentRef.current;
    if (s.w > 0 && c.width > 0) {
      apply(fitView(s.w, s.h, c.width, c.height, fitFloorRef.current), true);
      setAuto(true);
    }
  };
  const reset = () => {
    const s = sizeRef.current;
    zoomAt(s.w / 2, s.h / 2, 1, true);
  };
  const centerOn = (cx: number, cy: number, animate: boolean) => {
    const s = sizeRef.current;
    const k = viewRef.current.k;
    apply({ k, x: s.w / 2 - cx * k, y: s.h / 2 - cy * k }, animate);
  };

  // Mini-carte : visible seulement si le contenu dépasse le cadre.
  const overflow = width * view.k > size.w + 2 || height * view.k > size.h + 2 || view.x < -2 || view.y < -2;
  const ms = Math.min(MM_W / Math.max(width, 1), MM_H / Math.max(height, 1));
  const mmW = Math.max(24, width * ms);
  const mmH = Math.max(24, height * ms);
  const mmPoint = (e: ReactPointerEvent<HTMLDivElement>) => {
    const r = e.currentTarget.getBoundingClientRect();
    centerOn((e.clientX - r.left) / ms, (e.clientY - r.top) / ms, false);
  };
  const mmDown = (e: ReactPointerEvent<HTMLDivElement>) => {
    e.stopPropagation();
    e.currentTarget.setPointerCapture(e.pointerId);
    mmPoint(e);
  };
  const mmMove = (e: ReactPointerEvent<HTMLDivElement>) => {
    if (e.currentTarget.hasPointerCapture(e.pointerId)) mmPoint(e);
  };

  const pct = Math.round(view.k * 100);
  const cls = ["graph-frame", spaceDown ? "graph-frame--space" : "", dragging ? "graph-frame--drag" : ""].filter(Boolean).join(" ");
  const bg = 24 * view.k;
  return (
    <div
      ref={frameRef}
      className={cls}
      role="group"
      aria-label={label}
      tabIndex={0}
      data-testid="graph-frame"
      data-zoom={view.k.toFixed(3)}
      data-x={Math.round(view.x)}
      data-y={Math.round(view.y)}
      style={{ backgroundSize: `${bg}px ${bg}px`, backgroundPosition: `${view.x}px ${view.y}px` }}
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={endDrag}
      onPointerCancel={endDrag}
      onClickCapture={onClickCapture}
      onKeyDown={onKeyDown}
      onMouseEnter={() => {
        hoverRef.current = true;
      }}
      onMouseLeave={() => {
        hoverRef.current = false;
      }}
    >
      <div
        className={`graph-content${smooth ? " graph-content--smooth" : ""}`}
        data-testid="graph-content"
        style={{ width, height, transform: `translate(${view.x}px, ${view.y}px) scale(${view.k})` }}
      >
        {children}
      </div>
      <div className="graph-controls" role="toolbar" aria-label={t("graph.controls")} data-graph-ui>
        <button type="button" className="graph-btn" title={t("graph.zoomOut")} aria-label={t("graph.zoomOut")} data-testid="zoom-out" disabled={view.k <= MIN_ZOOM} onClick={() => zoomAt(size.w / 2, size.h / 2, view.k / STEP, true)}>
          <Minus size={14} aria-hidden="true" />
        </button>
        <button type="button" className="graph-btn" title={t("graph.zoomIn")} aria-label={t("graph.zoomIn")} data-testid="zoom-in" disabled={view.k >= MAX_ZOOM} onClick={() => zoomAt(size.w / 2, size.h / 2, view.k * STEP, true)}>
          <Plus size={14} aria-hidden="true" />
        </button>
        <button type="button" className="graph-btn graph-btn--text" title={t("graph.fitHint")} data-testid="zoom-fit" onClick={fit}>
          <Maximize2 size={13} aria-hidden="true" /> {t("graph.fit")}
        </button>
        <button type="button" className="graph-btn graph-btn--text graph-zoom mono" title={t("graph.resetHint")} aria-label={`${t("graph.level")} : ${pct} %`} data-testid="zoom-reset" onClick={reset}>
          {`${pct} %`}
        </button>
      </div>
      {overflow && (
        <div
          className="graph-minimap"
          style={{ width: mmW, height: mmH }}
          title={t("graph.minimap")}
          data-testid="minimap"
          data-graph-ui
          onPointerDown={mmDown}
          onPointerMove={mmMove}
        >
          {rects.map((r) => (
            <span key={r.id} className="graph-minimap-node" style={{ left: r.x * ms, top: r.y * ms, width: Math.max(2, r.w * ms), height: Math.max(2, r.h * ms) }} />
          ))}
          <span
            className="graph-minimap-view"
            data-testid="minimap-view"
            style={{
              left: (-view.x / view.k) * ms,
              top: (-view.y / view.k) * ms,
              width: (size.w / view.k) * ms,
              height: (size.h / view.k) * ms,
            }}
          />
        </div>
      )}
    </div>
  );
}

export default GraphCanvas;
