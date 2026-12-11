import { useEffect, useRef } from "react";
import { Channel, invoke } from "@tauri-apps/api/core";
import { Terminal as XTerm } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import "@xterm/xterm/css/xterm.css";

const THEME = {
  background: "#0a0d12",
  foreground: "#d5dbe6",
  cursor: "#f5a524",
  cursorAccent: "#0a0d12",
  selectionBackground: "#2b3a55",
  black: "#1a2030",
  red: "#f0616d",
  green: "#4cc38a",
  yellow: "#f5a524",
  blue: "#5b9dff",
  magenta: "#b78cf2",
  cyan: "#4ec9d4",
  white: "#d5dbe6",
  brightBlack: "#5b667d",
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

    return () => {
      observer.disconnect();
      input.dispose();
      term.dispose();
    };
  }, [sessionId]);

  useEffect(() => {
    if (active) {
      refit.current();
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
