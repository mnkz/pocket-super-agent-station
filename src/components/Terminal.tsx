import { useEffect, useRef, useState } from "react";
import { Channel, invoke } from "@tauri-apps/api/core";
import { Terminal as XTerm } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import "@xterm/xterm/css/xterm.css";
import { useTranslation } from "react-i18next";

type TerminalEvent =
  | { event: "output"; data: string }
  | { event: "exit"; data: number | null };

interface Props {
  projectId: number;
  cliId: string | null;
  agentId?: number | null;
  onClose: () => void;
}

function Terminal({ projectId, cliId, agentId = null, onClose }: Props) {
  const { t } = useTranslation();
  const host = useRef<HTMLDivElement>(null);
  const [exitCode, setExitCode] = useState<number | null | undefined>(undefined);
  const [error, setError] = useState<string>("");

  useEffect(() => {
    const el = host.current;
    if (el === null) return;
    const term = new XTerm({ cursorBlink: true, fontSize: 13 });
    const fit = new FitAddon();
    term.loadAddon(fit);
    term.open(el);
    fit.fit();

    let sessionId: number | null = null;
    let disposed = false;

    const channel = new Channel<TerminalEvent>();
    channel.onmessage = (msg) => {
      if (msg.event === "output") term.write(msg.data);
      else setExitCode(msg.data);
    };

    invoke<number>("spawn_terminal", {
      projectId,
      cliId,
      agentId,
      cols: term.cols,
      rows: term.rows,
      onOutput: channel,
    })
      .then((id) => {
        if (disposed) {
          void invoke<void>("kill_terminal", { id });
          return;
        }
        sessionId = id;
        fit.fit();
        void invoke<void>("resize_terminal", { id, cols: term.cols, rows: term.rows }).catch(
          () => undefined,
        );
      })
      .catch((e: unknown) => setError(String(e)));

    const input = term.onData((data) => {
      if (sessionId !== null) {
        void invoke<void>("write_terminal", { id: sessionId, data }).catch(() => undefined);
      }
    });

    const observer = new ResizeObserver(() => {
      fit.fit();
      if (sessionId !== null) {
        void invoke<void>("resize_terminal", {
          id: sessionId,
          cols: term.cols,
          rows: term.rows,
        }).catch(() => undefined);
      }
    });
    observer.observe(el);

    return () => {
      disposed = true;
      observer.disconnect();
      input.dispose();
      if (sessionId !== null) void invoke<void>("kill_terminal", { id: sessionId });
      term.dispose();
    };
  }, [projectId, cliId, agentId]);

  return (
    <div>
      <div>
        <button type="button" onClick={onClose}>
          {t("terminal.close")}
        </button>{" "}
        <small>
          {exitCode === undefined
            ? t("terminal.running")
            : t("terminal.exited", { code: exitCode ?? "?" })}
        </small>
      </div>
      {error !== "" && <p role="alert">{error}</p>}
      <div ref={host} style={{ height: "24em", background: "#000" }} />
    </div>
  );
}

export default Terminal;
