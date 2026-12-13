import { useEffect, useRef } from "react";
import { registerTerminal } from "../native";
import { Channel, invoke } from "@tauri-apps/api/core";
import { Terminal as XTerm } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import "@xterm/xterm/css/xterm.css";

const THEME = {
  background: "#0f0f10",
  foreground: "#ededed",
  cursor: "#FF7A00",
  cursorAccent: "#0f0f10",
  selectionBackground: "#3a3a3f",
  black: "#232325",
  red: "#f0616d",
  green: "#4cc38a",
  yellow: "#FF7A00",
  blue: "#5b9dff",
  magenta: "#b78cf2",
  cyan: "#4ec9d4",
  white: "#ededed",
  brightBlack: "#85858b",
  brightRed: "#ff8a93",
  brightGreen: "#7ddcae",
  brightYellow: "#ffc15e",
  brightBlue: "#8bb9ff",
  brightMagenta: "#cfb0f7",
  brightCyan: "#82e0e8",
  brightWhite: "#ffffff",
};

interface Props {
  sessionId: number;
  active: boolean;
}

/** Terminal xterm lié à une session ; reste monté (masqué) quand il n'est pas actif. */
function Terminal({ sessionId, active }: Props) {
  const host = useRef<HTMLDivElement>(null);
  const refit = useRef<() => void>(() => undefined);
  const initiallyActive = useRef<boolean>(active);
  const focus = useRef<() => void>(() => undefined);
  const repaint = useRef<() => void>(() => undefined);

  useEffect(() => {
    const el = host.current;
    if (el === null) return;
    const term = new XTerm({
      cursorBlink: true,
      fontSize: 13,
      fontFamily: "'JetBrains Mono Variable', Consolas, monospace",
      theme: THEME,
    });
    const fit = new FitAddon();
    term.loadAddon(fit);
    term.open(el);

    const doFit = () => {
      if (el.clientWidth === 0 || el.clientHeight === 0) return;
      fit.fit();
      void invoke<void>("resize_terminal", {
        id: sessionId,
        cols: term.cols,
        rows: term.rows,
      }).catch(() => undefined);
    };
    refit.current = doFit;
    focus.current = () => term.focus();
    // Un terminal masqué ne se repeint pas : on force l'affichage au retour.
    repaint.current = () => term.refresh(0, Math.max(0, term.rows - 1));
    doFit();
    if (initiallyActive.current) term.focus();

    const channel = new Channel<string>();
    channel.onmessage = (text) => term.write(text);
    void invoke<void>("attach_terminal", { sessionId, onOutput: channel }).catch(() => undefined);

    const input = term.onData((data) => {
      void invoke<void>("write_terminal", { id: sessionId, data }).catch(() => undefined);
    });
    const observer = new ResizeObserver(doFit);
    observer.observe(el);

    const unregister = registerTerminal(el.closest<HTMLElement>(".xterm-host") ?? el, {
      getSelection: () => term.getSelection(),
      paste: (text) => term.paste(text),
      selectAll: () => term.selectAll(),
    });

    return () => {
      unregister();
      observer.disconnect();
      input.dispose();
      term.dispose();
    };
  }, [sessionId]);

  useEffect(() => {
    if (active) {
      refit.current();
      requestAnimationFrame(() => repaint.current());
      focus.current();
    }
  }, [active]);

  return (
    <div
      ref={host}
      className="xterm-host"
      hidden={!active}
      onClick={() => focus.current()}
    />
  );
}

export default Terminal;
