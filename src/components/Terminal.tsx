import { useEffect, useRef } from "react";
import { Channel, invoke } from "@tauri-apps/api/core";
import { Terminal as XTerm } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import "@xterm/xterm/css/xterm.css";

interface Props {
  sessionId: number;
  active: boolean;
}

/** Terminal xterm lié à une session ; reste monté (masqué) quand il n'est pas actif. */
function Terminal({ sessionId, active }: Props) {
  const host = useRef<HTMLDivElement>(null);
  const refit = useRef<() => void>(() => undefined);

  useEffect(() => {
    const el = host.current;
    if (el === null) return;
    const term = new XTerm({ cursorBlink: true, fontSize: 13 });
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
    doFit();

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
    if (active) refit.current();
  }, [active]);

  return <div ref={host} style={{ height: "24em", background: "#000", display: active ? "block" : "none" }} />;
}

export default Terminal;
