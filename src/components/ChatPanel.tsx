import Splitter, { usePaneSize } from "./Splitter";
import { useCallback, useEffect, useRef, useState, type KeyboardEvent } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { ask } from "@tauri-apps/plugin-dialog";
import { useTranslation } from "react-i18next";
import {
  CheckCircle2,
  CircleHelp,
  ExternalLink,
  Lightbulb,
  Zap,
  MessageSquareText,
  MessageSquare,
  PanelLeftClose,
  PanelLeftOpen,
  Play,
  Send,
  ShieldCheck,
  Square,
  SquareTerminal,
  Trash2,
  Wallet,
  XCircle,
  type LucideIcon,
} from "lucide-react";
import { chatRes, knownRule, orchestratorRes, RULE_LABELS, type ChatMessage, type OrchestratorState } from "../hooks/chat";
import { errMsg } from "../hooks/resource";
import { useToast } from "../hooks/useToast";
import { RoleIcon } from "./RoleBadge";
import { formatUsd } from "../format";
import { clisRes } from "../hooks/data";

const COLLAPSED_KEY = "chat.collapsed";
const EXAMPLES = ["tests", "review", "bug"] as const;
const STATUS_POLL_MS = 5000;
/** Sous cette largeur, le chat est replié tant que l'utilisateur ne l'a pas ouvert. */
const NARROW_PX = 1400;

interface Props {
  projectId: number;
  /** Sélectionne l'agent dans le graphe. */
  onSelectAgent: (agentId: number) => void;
  /** Affiche le terminal de cette session. */
  onOpenTerminal: (sessionId: number) => void;
}

const EVENT_ICONS: Record<string, LucideIcon> = {
  started: Play,
  done: CheckCircle2,
  failed: XCircle,
  stopped: Square,
  budget: Wallet,
  lesson: Lightbulb,
  review: MessageSquareText,
  trust: ShieldCheck,
  auto: Zap,
};

const CANCEL_KEYS = {
  failed: "chat.event.reviewCancelledFailed",
  stopped: "chat.event.reviewCancelledStopped",
  noChanges: "chat.event.reviewCancelledNoChanges",
  error: "chat.event.reviewCancelledError",
} as const;

function initialCollapsed(): boolean {
  try {
    const stored = localStorage.getItem(COLLAPSED_KEY);
    if (stored !== null) return stored === "1";
  } catch {
    // Pas de mémoire : on retombe sur la règle de largeur.
  }
  return window.innerWidth < NARROW_PX;
}

function EventLine({ m, onSelectAgent }: { m: ChatMessage; onSelectAgent: (id: number) => void }) {
  const { t, i18n } = useTranslation();
  const clis = clisRes.use("all").data;
  const toast = useToast();
  const name = m.meta?.name ?? m.text;
  const Icon = EVENT_ICONS[m.kind] ?? Play;
  let label: string;
  if (m.kind === "started") {
    label = t("chat.event.started", { name, profile: m.meta?.profile ?? "" });
  } else if (m.kind === "budget") {
    label = t("chat.event.budget", {
      name,
      spent: formatUsd(m.meta?.spentUsd ?? 0, i18n.language),
      limit: formatUsd(m.meta?.limitUsd ?? 0, i18n.language),
      scope: t(m.meta?.scope === "day" ? "budget.scopeDay" : "budget.scopeAgent"),
    });
  } else if (m.kind === "trust") {
    label = t(m.meta?.auto === true ? "chat.event.trust" : "chat.event.trustManual", { name });
  } else if (m.kind === "auto") {
    const key = m.meta?.key ?? m.text;
    label = t("chat.autoRule", { rule: knownRule(key) ? t(RULE_LABELS[key]) : t("chat.ruleOther", { key }) });
  } else if (m.kind === "lesson") {
    label = t("chat.event.lesson", { name: name ?? "", text: m.meta?.text ?? m.text });
  } else if (m.kind === "review") {
    const count = m.meta?.count ?? 0;
    const author = m.meta?.author ?? "";
    label =
      m.meta?.direction === "cancelled"
        ? t(CANCEL_KEYS[m.meta.reason ?? "failed"], { author, detail: m.meta.detail ?? "" })
        : m.meta?.direction === "received"
        ? t("chat.event.reviewReceived", { reviewer: clis?.find((c) => c.id === m.meta?.reviewer)?.name ?? m.meta.reviewer ?? "", name, count })
        : t("chat.event.reviewSent", { name, count });
  } else if (m.kind === "stopped") {
    label = t("chat.event.stopped", { name });
  } else if (m.kind === "done") {
    label = t("chat.event.done", { name });
  } else {
    const code = m.meta?.code;
    label =
      code === null || code === undefined
        ? t("chat.event.failed", { name })
        : t("chat.event.failedCode", { name, code });
  }
  const d = m.meta?.diff;
  const diff =
    d === null || d === undefined ? null : d.filesChanged === 0 ? (
      <span className="muted">{t("chat.event.noDiff")}</span>
    ) : (
      <span className="mono">
        <span className="add">+{d.insertions}</span> <span className="del">−{d.deletions}</span>{" "}
        <span className="muted">{t("activity.files", { count: d.filesChanged })}</span>
      </span>
    );
  const content = (
    <>
      <Icon size={12} aria-hidden="true" className={`chat-event-icon chat-event-icon--${m.kind}`} />
      <span className="chat-event-text">{label}</span>
      {diff}
    </>
  );
  if (m.kind === "auto") {
    const key = m.meta?.key ?? m.text;
    return (
      <li className="chat-event">
        {content}
        <button
          type="button"
          className="btn btn--sm btn--soft"
          onClick={() => {
            invoke("chat_always_set", { projectId: m.projectId, key, on: false })
              .then(() => chatRes.reload(m.projectId))
              .catch((e: unknown) => toast.error(`${t("chat.revokeFailed")} : ${errMsg(e)}`));
          }}
        >
          {t("chat.autoCancel")}
        </button>
      </li>
    );
  }
  if (m.agentId === null) return <li className="chat-event">{content}</li>;
  const agentId = m.agentId;
  return (
    <li>
      <button
        type="button"
        className="chat-event chat-event--link"
        title={t("chat.openAgent", { name })}
        onClick={() => onSelectAgent(agentId)}
      >
        {content}
      </button>
    </li>
  );
}

/** Réponse rapide à la demande d'un agent : boutons des options proposées et saisie libre. */
function AskReply({ m }: { m: ChatMessage }) {
  const { t } = useTranslation();
  const toast = useToast();
  const [text, setText] = useState<string>("");
  const [busy, setBusy] = useState<boolean>(false);
  const options = m.meta?.options ?? [];
  const send = (value: string, always = false) => {
    const v = value.trim();
    if (v === "" || busy || m.agentId === null) return;
    setBusy(true);
    invoke<ChatMessage>("answer_ask", {
      projectId: m.projectId,
      agentId: m.agentId,
      text: v,
      messageId: m.id,
      always,
    })
      .then(() => setText(""))
      .catch((e: unknown) => toast.error(`${t("chat.answerFailed")} : ${errMsg(e)}`))
      .finally(() => setBusy(false));
  };
  return (
    <div className="ask-reply" data-testid="ask-reply">
      {(options.length > 0 || m.meta?.key !== undefined) && (
        <div className="ask-options">
          {options.map((o) => (
            <button key={o} type="button" className="btn btn--soft btn--sm" disabled={busy} onClick={() => send(o)}>
              {o}
            </button>
          ))}
          {m.meta?.key !== undefined && (
            <button type="button" className="btn btn--soft btn--sm" disabled={busy} onClick={() => send("oui", true)}>
              {t("chat.alwaysYes")}
            </button>
          )}
        </div>
      )}
      <form
        className="ask-form"
        onSubmit={(e) => {
          e.preventDefault();
          send(text);
        }}
      >
        <input
          type="text"
          value={text}
          disabled={busy}
          placeholder={t("chat.answerPlaceholder")}
          aria-label={t("chat.answerPlaceholder")}
          onChange={(e) => setText(e.target.value)}
        />
        <button type="submit" className="btn btn--sm btn--primary" disabled={busy || text.trim() === ""}>
          {t("chat.answerSend")}
        </button>
      </form>
    </div>
  );
}

function Bubble({ m, answerable }: { m: ChatMessage; answerable: boolean }) {
  const { t, i18n } = useTranslation();
  const toast = useToast();
  const time = new Date(m.createdAt).toLocaleTimeString(i18n.language, { hour: "2-digit", minute: "2-digit" });
  if (m.role === "user") {
    return (
      <li className="chat-msg chat-msg--user">
        <div className="chat-bubble">{m.text}</div>
        <span className="chat-meta mono">
          {t("chat.you")} · {time}
        </span>
      </li>
    );
  }
  const ask = m.kind === "ask";
  // Un agent enfant garde le rôle « orchestrator » en base : son nom vient de `meta.from`.
  const author = m.meta?.from ?? t("chat.orchestrator");
  const openFile = () => {
    invoke("open_chat_file", { projectId: m.projectId, messageId: m.id }).catch((e: unknown) =>
      toast.error(`${t("chat.openFailed")} : ${errMsg(e)}`),
    );
  };
  return (
    <li className={ask ? "chat-msg chat-msg--orch chat-msg--ask" : "chat-msg chat-msg--orch"}>
      <span className="chat-avatar" aria-hidden="true">
        {ask ? <CircleHelp size={13} /> : <RoleIcon role={m.meta?.fromRole ?? "orchestrator"} size={13} />}
      </span>
      <div className="chat-col">
        {ask && <span className="chat-ask-tag">{t("chat.asking")}</span>}
        <div className="chat-bubble">{m.text}</div>
        {m.meta?.open !== undefined && (
          <button type="button" className="btn btn--soft btn--sm" onClick={openFile}>
            <ExternalLink size={12} aria-hidden="true" /> {t("chat.open")}
          </button>
        )}
        {ask && answerable && m.agentId !== null && <AskReply m={m} />}
        <span className="chat-meta mono">
          {author} · {time}
        </span>
      </div>
    </li>
  );
}

function stateLabelKey(s: OrchestratorState): `chat.state.${OrchestratorState}` {
  return `chat.state.${s}`;
}

function ChatPanel({ projectId, onSelectAgent, onOpenTerminal }: Props) {
  const { t } = useTranslation();
  const toast = useToast();
  const pane = usePaneSize("chat", 320, 240, () => Math.min(640, Math.floor(window.innerWidth * 0.5)));
  const [collapsed, setCollapsed] = useState<boolean>(initialCollapsed);
  const [draft, setDraft] = useState<string>("");
  const [sending, setSending] = useState<boolean>(false);
  const [error, setError] = useState<string>("");
  const listRef = useRef<HTMLUListElement>(null);
  const inputRef = useRef<HTMLTextAreaElement>(null);
  const chat = chatRes.use(projectId);
  const status = orchestratorRes.use(projectId).data;
  const messages = chat.data ?? [];

  // Le chat et l'état de l'orchestrateur se rechargent aux événements et toutes les 5 s (« attend » = silence).
  useEffect(() => {
    const unlisteners = [
      listen<number>("chat-changed", (e) => {
        if (e.payload === projectId) void chatRes.reload(projectId);
      }),
      listen("sessions-changed", () => void orchestratorRes.reload(projectId)),
      listen("alerts-changed", () => void orchestratorRes.reload(projectId)),
    ];
    const timer = window.setInterval(() => void orchestratorRes.reload(projectId), STATUS_POLL_MS);
    return () => {
      window.clearInterval(timer);
      for (const u of unlisteners) void u.then((fn) => fn());
    };
  }, [projectId]);

  // Défilement automatique vers le bas à chaque nouveau message.
  const last = messages[messages.length - 1]?.id ?? 0;
  useEffect(() => {
    const el = listRef.current;
    if (el !== null) el.scrollTop = el.scrollHeight;
  }, [last, collapsed]);

  const toggle = () => {
    setCollapsed((c) => {
      try {
        localStorage.setItem(COLLAPSED_KEY, c ? "0" : "1");
      } catch {
        // Réglage d'affichage seulement : on continue sans mémoire.
      }
      return !c;
    });
  };

  const send = useCallback(
    async (raw: string) => {
      const text = raw.trim();
      if (text === "" || sending) return;
      setSending(true);
      setError("");
      try {
        try {
          await invoke("send_chat", { projectId, text });
        } catch (e) {
          // Aucun orchestrateur : rien ne part sans l'accord de l'utilisateur.
          if (errMsg(e) !== "needs-orchestrator") throw e;
          if (!(await ask(t("chat.startOrchestrator"), { kind: "info" }))) return;
          await invoke("send_chat", { projectId, text, startOrchestrator: true });
        }
        setDraft("");
        await Promise.all([chatRes.reload(projectId), orchestratorRes.reload(projectId)]);
      } catch (e) {
        setError(`${t("chat.sendFailed")} : ${errMsg(e)}`);
      } finally {
        setSending(false);
      }
    },
    [projectId, sending, t],
  );

  // La zone est désactivée pendant l'envoi : on lui rend le focus ensuite.
  useEffect(() => {
    if (!sending && !collapsed) inputRef.current?.focus({ preventScroll: true });
  }, [sending, collapsed]);

  const onKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
      e.preventDefault();
      void send(draft);
    }
  };

  const clear = () => {
    invoke("clear_chat", { projectId })
      .then(() => chatRes.reload(projectId))
      .catch((e: unknown) => toast.error(`${t("chat.clearFailed")} : ${errMsg(e)}`));
  };

  const state: OrchestratorState = status?.state ?? "none";

  if (collapsed) {
    return (
      <aside className="chat chat--collapsed" aria-label={t("chat.region")}>
        <button type="button" className="icon-btn" aria-label={t("chat.expand")} title={t("chat.expand")} onClick={toggle}>
          <PanelLeftOpen size={15} aria-hidden="true" />
        </button>
        <MessageSquare size={15} aria-hidden="true" className="chat-rail-icon" />
        <span className={`dot dot--${state === "running" ? "running" : state === "waiting" ? "waiting" : "none"}`} title={t(stateLabelKey(state))} />
      </aside>
    );
  }

  return (
    <aside className="chat" aria-label={t("chat.region")} style={{ width: pane.size, flexBasis: pane.size }}>
      <Splitter pane={pane} orientation="vertical" label={t("panes.chat")} />
      <header className="chat-head">
        <div className="chat-head-main">
          <h2 className="chat-title">
            <RoleIcon role="orchestrator" size={14} /> {t("chat.title")}
          </h2>
          <span className="chat-state small" role="status">
            <span className={`dot dot--${state === "running" ? "running" : state === "waiting" ? "waiting" : "none"}`} aria-hidden="true" />
            {t(stateLabelKey(state))}
          </span>
        </div>
        <button
          type="button"
          className="icon-btn"
          aria-label={t("chat.openTerminal")}
          title={t("chat.openTerminal")}
          disabled={status?.sessionId === null || status?.sessionId === undefined}
          onClick={() => {
            if (status?.sessionId !== null && status?.sessionId !== undefined) onOpenTerminal(status.sessionId);
          }}
        >
          <SquareTerminal size={14} aria-hidden="true" />
        </button>
        <button
          type="button"
          className="icon-btn icon-btn--danger"
          aria-label={t("chat.clear")}
          title={t("chat.clear")}
          disabled={messages.length === 0}
          onClick={clear}
        >
          <Trash2 size={14} aria-hidden="true" />
        </button>
        <button type="button" className="icon-btn" aria-label={t("chat.collapse")} title={t("chat.collapse")} onClick={toggle}>
          <PanelLeftClose size={15} aria-hidden="true" />
        </button>
      </header>
      {chat.data === undefined && !chat.loading && chat.error !== "" && (
        <p role="alert" className="alert alert--inline">{`${t("chat.loadFailed")} : ${chat.error}`}</p>
      )}
      {messages.length === 0 && chat.data !== undefined ? (
        <div className="chat-empty">
          <MessageSquare size={22} aria-hidden="true" />
          <strong>{t("chat.emptyTitle")}</strong>
          <p className="muted small">{t("chat.emptyHint")}</p>
          <ul className="chat-examples" aria-label={t("chat.examplesLabel")}>
            {EXAMPLES.map((k) => (
              <li key={k}>
                <button
                  type="button"
                  className="chat-example"
                  onClick={() => {
                    setDraft(t(`chat.examples.${k}`));
                    inputRef.current?.focus();
                  }}
                >
                  {t(`chat.examples.${k}`)}
                </button>
              </li>
            ))}
          </ul>
        </div>
      ) : (
        <ul className="chat-list" ref={listRef}>
          {messages.map((m, i) =>
            m.role === "event" ? (
              <EventLine key={m.id} m={m} onSelectAgent={onSelectAgent} />
            ) : (
              // Une demande reste sans réponse tant qu'aucun message de l'utilisateur ne la suit.
              <Bubble key={m.id} m={m} answerable={!messages.slice(i + 1).some((x) => x.role === "user")} />
            ),
          )}
        </ul>
      )}
      <form
        className="chat-form"
        onSubmit={(e) => {
          e.preventDefault();
          void send(draft);
        }}
      >
        {error !== "" && <p role="alert" className="alert alert--inline">{error}</p>}
        <div className="chat-input-row">
          <textarea
            ref={inputRef}
            className="chat-input"
            rows={2}
            value={draft}
            disabled={sending}
            placeholder={t("chat.placeholder")}
            aria-label={t("chat.placeholder")}
            onChange={(e) => setDraft(e.target.value)}
            onKeyDown={onKeyDown}
          />
          <button
            type="submit"
            className="btn btn--primary chat-send"
            disabled={sending || draft.trim() === ""}
            aria-label={sending ? t("chat.sending") : t("chat.send")}
            title={sending ? t("chat.sending") : t("chat.send")}
          >
            <Send size={14} aria-hidden="true" />
          </button>
        </div>
        <span className="chat-hint small muted">{t("chat.hint")}</span>
      </form>
    </aside>
  );
}

export default ChatPanel;
