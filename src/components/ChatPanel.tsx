import { useDraft } from "../hooks/useDraft";
import Splitter, { usePaneSize } from "./Splitter";
import { useCallback, useEffect, useRef, useState, type ClipboardEvent, type DragEvent, type KeyboardEvent } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { ask } from "@tauri-apps/plugin-dialog";
import { AskReply } from "./DecisionCards";
import { useDecisions } from "../hooks/decisions";
import { useTranslation } from "react-i18next";
import type { TFunction } from "i18next";
import {
  CheckCircle2,
  CircleHelp,
  ExternalLink,
  Lightbulb,
  Paperclip,
  X,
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
import { chatRes, knownRule, orchestratorRes, RULE_LABELS, threadKey, threadRes, type ChatMessage, type OrchestratorState } from "../hooks/chat";
import { errMsg } from "../hooks/resource";
import { useShortcuts } from "../shortcuts";
import { useToast } from "../hooks/useToast";
import { RoleIcon } from "./RoleBadge";
import { formatUsd } from "../format";
import { clisRes } from "../hooks/data";
import RecipeCard from "./RecipeCard";
import { presetChoiceRes, presetsRes, setPreset, type Preset } from "../hooks/station";

const COLLAPSED_KEY = "chat.collapsed";
const MAX_IMAGES = 5;
const MAX_IMAGE_BYTES = 10 * 1024 * 1024;
const IMAGE_TYPES = ["image/png", "image/jpeg", "image/webp", "image/gif"];

/** Images jointes en attente par projet : mémoire du module seulement (pas de rechargement de fenêtre). */
const pendingImages = new Map<number, Draft[]>();

function usePendingImages(projectId: number): [Draft[], (u: Draft[] | ((cur: Draft[]) => Draft[])) => void] {
  const [state, setState] = useState<{ projectId: number; list: Draft[] }>(() => ({
    projectId,
    list: pendingImages.get(projectId) ?? [],
  }));
  let current = state;
  if (state.projectId !== projectId) {
    current = { projectId, list: pendingImages.get(projectId) ?? [] };
    setState(current);
  }
  const set = useCallback(
    (u: Draft[] | ((cur: Draft[]) => Draft[])) => {
      const next = typeof u === "function" ? u(pendingImages.get(projectId) ?? []) : u;
      if (next.length === 0) pendingImages.delete(projectId);
      else pendingImages.set(projectId, next);
      setState({ projectId, list: next });
    },
    [projectId],
  );
  return [current.list, set];
}

interface Draft {
  id: number;
  /** URL `data:` de l'image (aperçu et envoi). */
  url: string;
}

function readAsDataUrl(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const r = new FileReader();
    r.onload = () => (typeof r.result === "string" ? resolve(r.result) : reject(new Error("read")));
    r.onerror = () => reject(new Error("read"));
    r.readAsDataURL(file);
  });
}

const imageCache = new Map<string, string>();

/** Miniature d'une image du chat ; un clic l'agrandit dans une surcouche. */
function ChatImage({ projectId, path }: { projectId: number; path: string }) {
  const { t } = useTranslation();
  const [url, setUrl] = useState<string | null>(imageCache.get(path) ?? null);
  const [failed, setFailed] = useState<boolean>(false);
  const [big, setBig] = useState<boolean>(false);
  useEffect(() => {
    if (url !== null) return;
    let alive = true;
    invoke<string>("attachment_data", { projectId, path })
      .then((u) => {
        imageCache.set(path, u);
        if (alive) setUrl(u);
      })
      .catch(() => {
        if (alive) setFailed(true);
      });
    return () => {
      alive = false;
    };
  }, [projectId, path, url]);
  useEffect(() => {
    if (!big) return;
    const onKey = (e: globalThis.KeyboardEvent) => {
      if (e.key === "Escape") setBig(false);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [big]);
  if (failed) return <span className="muted small">{t("chat.imageUnreadable")}</span>;
  if (url === null) return <span className="chat-thumb chat-thumb--loading" aria-hidden="true" />;
  return (
    <>
      <button type="button" className="chat-thumb-btn" aria-label={t("chat.imageAlt")} onClick={() => setBig(true)}>
        <img className="chat-thumb" src={url} alt={t("chat.imageAlt")} />
      </button>
      {big && (
        <div className="image-overlay" role="dialog" aria-modal="true" aria-label={t("chat.imageAlt")} onClick={() => setBig(false)}>
          <img src={url} alt={t("chat.imageAlt")} />
          <button type="button" className="icon-btn image-overlay-close" aria-label={t("chat.imageClose")} onClick={() => setBig(false)}>
            <X size={16} aria-hidden="true" />
          </button>
        </div>
      )}
    </>
  );
}
const EXAMPLES = ["tests", "review", "bug"] as const;
const STATUS_POLL_MS = 5000;
/** Sous cette largeur, le chat est replié tant que l'utilisateur ne l'a pas ouvert. */
const NARROW_PX = 1400;

interface Props {
  projectId: number;
  /** Agent choisi dans le graphe, la liste ou les onglets de terminal : le chat montre le fil de son orchestrateur. */
  focusAgentId: number | null;
  /** Sélectionne l'agent dans le graphe. */
  onSelectAgent: (agentId: number) => void;
  /** Affiche le terminal de cette session. */
  onOpenTerminal: (sessionId: number) => void;
  /** Dans l'espace agent : ni poignée, ni repli, la largeur vient du conteneur. */
  embedded?: boolean;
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

/** Réponses d'une question d'agent : abonné aux décisions seulement pour les messages `ask`. */
function AskActions({ m }: { m: ChatMessage }) {
  const pending = useDecisions(m.projectId).find((d) => d.kind === "ask" && d.messageId === m.id);
  if (pending?.kind !== "ask") return null;
  return (
    <AskReply
      compact
      projectId={m.projectId}
      agentId={pending.agentId}
      messageId={m.id}
      options={m.meta?.options ?? []}
      always={m.meta?.key !== undefined}
    />
  );
}

function Bubble({ m }: { m: ChatMessage }) {
  const { t, i18n } = useTranslation();
  const toast = useToast();
  const time = new Date(m.createdAt).toLocaleTimeString(i18n.language, { hour: "2-digit", minute: "2-digit" });
  if (m.role === "user") {
    return (
      <li className="chat-msg chat-msg--user">
        {m.text !== "" && <div className="chat-bubble">{m.text}</div>}
        {(m.meta?.images ?? []).length > 0 && (
          <div className="chat-thumbs">
            {(m.meta?.images ?? []).map((p) => (
              <ChatImage key={p} projectId={m.projectId} path={p} />
            ))}
          </div>
        )}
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
    <li data-msg={m.id} className={ask ? "chat-msg chat-msg--orch chat-msg--ask" : "chat-msg chat-msg--orch"}>
      <span className="chat-avatar" aria-hidden="true">
        {ask ? <CircleHelp size={13} /> : <RoleIcon role={m.meta?.fromRole ?? "orchestrator"} size={13} />}
      </span>
      <div className="chat-col">
        {ask && <span className="chat-ask-tag">{t("chat.asking")}</span>}
        <div className="chat-bubble">{m.text}</div>
        {ask && ((m.meta?.options ?? []).length > 0 || m.meta?.key !== undefined) && <AskActions m={m} />}
        {m.meta?.open !== undefined && (
          <button type="button" className="btn btn--soft btn--sm" onClick={openFile}>
            <ExternalLink size={12} aria-hidden="true" /> {t("chat.open")}
          </button>
        )}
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

/** Libellé ou description d'un preset : clé i18n si elle commence par `preset.`, sinon texte brut. */
function presetText(t: TFunction, v: string): string {
  return v.startsWith("preset.") ? t(v, { defaultValue: v }) : v;
}

/** Menu compact du preset de la demande, près du bouton d'envoi. */
function PresetMenu({ projectId, disabled }: { projectId: number; disabled: boolean }) {
  const { t } = useTranslation();
  const toast = useToast();
  const presets: Preset[] = presetsRes.use(0).data ?? [];
  const chosen = presetChoiceRes.use(projectId).data;
  const current = presets.find((p) => p.id === chosen);
  if (presets.length === 0 || !current) return null;
  return (
    <select
      className="chat-preset"
      value={current.id}
      disabled={disabled}
      aria-label={t("chat.presetLabel")}
      title={`${presetText(t, current.name)} — ${presetText(t, current.description)} — ${t("chat.presetHint")}`}
      onChange={(e) => {
        setPreset(projectId, e.target.value).catch((err: unknown) => toast.error(errMsg(err)));
      }}
    >
      {presets.map((p) => (
        <option key={p.id} value={p.id} title={`${presetText(t, p.name)} — ${presetText(t, p.description)}`}>
          {presetText(t, p.name)}
        </option>
      ))}
    </select>
  );
}

function ChatPanel({ projectId, focusAgentId, onSelectAgent, onOpenTerminal, embedded = false }: Props) {
  const { t, i18n } = useTranslation();
  const toast = useToast();
  const [confirmStop, setConfirmStop] = useState<boolean>(false);
  const [restarting, setRestarting] = useState<boolean>(false);
  const pane = usePaneSize("chat", 320, 240, () => Math.min(640, Math.floor(window.innerWidth * 0.5)));
  const [collapsed, setCollapsed] = useState<boolean>(initialCollapsed);
  const [draft, setDraft, clearDraft] = useDraft(`chat:${projectId}`);
  const [sending, setSending] = useState<boolean>(false);
  const [images, setImages] = usePendingImages(projectId);
  const nextImage = useRef<number>(Math.max(0, ...[...pendingImages.values()].flat().map((i) => i.id)) + 1);
  const fileRef = useRef<HTMLInputElement>(null);
  const [error, setError] = useState<string>("");
  const listRef = useRef<HTMLUListElement>(null);
  const inputRef = useRef<HTMLTextAreaElement>(null);
  // Fil affiché : l'agent choisi en dehors du chat, ou celui qui vient de recevoir un message.
  const [focus, setFocus] = useState<number | null>(focusAgentId);
  const [seenFocus, setSeenFocus] = useState<number | null>(focusAgentId);
  if (seenFocus !== focusAgentId) {
    setSeenFocus(focusAgentId);
    setFocus(focusAgentId);
  }
  const key = threadKey(projectId, focus);
  const chat = threadRes.use(key);
  const thread = chat.data?.orchestrator ?? null;
  const reloadChat = useCallback(
    (k: string) => Promise.all([chatRes.reload(projectId), threadRes.reload(k)]).then(() => undefined),
    [projectId],
  );
  const status = orchestratorRes.use(projectId).data;
  const messages = chat.data?.messages ?? [];

  // Le chat et l'état de l'orchestrateur se rechargent aux événements et toutes les 5 s (« attend » = silence).
  useEffect(() => {
    const unlisteners = [
      listen<number>("chat-changed", (e) => {
        if (e.payload === projectId) void reloadChat(key);
      }),
      listen("sessions-changed", () => void orchestratorRes.reload(projectId)),
      listen("alerts-changed", () => void orchestratorRes.reload(projectId)),
    ];
    const timer = window.setInterval(() => void orchestratorRes.reload(projectId), STATUS_POLL_MS);
    return () => {
      window.clearInterval(timer);
      for (const u of unlisteners) void u.then((fn) => fn());
    };
  }, [projectId, reloadChat, key]);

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

  const addFiles = useCallback(
    async (files: File[]) => {
      const pics = files.filter((f) => IMAGE_TYPES.includes(f.type) && f.size <= MAX_IMAGE_BYTES);
      if (pics.length < files.length) setError(t("chat.imageRejected"));
      if (pics.length === 0) return;
      try {
        const urls = await Promise.all(pics.map(readAsDataUrl));
        setImages((cur) => {
          if (cur.length + urls.length > MAX_IMAGES) setError(t("chat.imageTooMany"));
          return [...cur, ...urls.map((url) => ({ id: nextImage.current++, url }))].slice(0, MAX_IMAGES);
        });
      } catch {
        setError(t("chat.imageUnreadable"));
      }
    },
    [t, setImages],
  );

  const onPaste = (e: ClipboardEvent<HTMLTextAreaElement>) => {
    const files = Array.from(e.clipboardData.files).filter((f) => f.type.startsWith("image/"));
    if (files.length > 0) {
      e.preventDefault();
      void addFiles(files);
    }
  };

  const onDrop = (e: DragEvent<HTMLFormElement>) => {
    const files = Array.from(e.dataTransfer.files);
    if (files.length > 0) {
      e.preventDefault();
      void addFiles(files);
    }
  };

  const send = async (raw: string) => {
      const text = raw.trim();
      if ((text === "" && images.length === 0) || sending) return;
      const pics = images.map((i) => i.url);
      setSending(true);
      setError("");
      try {
        let sent: ChatMessage;
        try {
          sent = await invoke<ChatMessage>("send_chat", { projectId, text, images: pics, orchestratorId: thread?.id ?? null });
        } catch (e) {
          // Aucun orchestrateur : rien ne part sans l'accord de l'utilisateur.
          if (errMsg(e) !== "needs-orchestrator") throw e;
          if (!(await ask(t("chat.startOrchestrator"), { kind: "info" }))) return;
          sent = await invoke<ChatMessage>("send_chat", {
            projectId,
            text,
            startOrchestrator: true,
            images: pics,
            orchestratorId: thread?.id ?? null,
          });
        }
        clearDraft();
        setImages([]);
        // Le fil suit le message : un orchestrateur relancé ouvre son propre fil.
        const next = sent.agentId ?? focus;
        setFocus(next);
        await Promise.all([reloadChat(threadKey(projectId, next)), orchestratorRes.reload(projectId)]);
      } catch (e) {
        setError(`${t("chat.sendFailed")} : ${errMsg(e)}`);
      } finally {
        setSending(false);
      }
  };

  // La zone est désactivée pendant l'envoi : on lui rend le focus ensuite.
  useEffect(() => {
    if (!sending && !collapsed) inputRef.current?.focus({ preventScroll: true });
  }, [sending, collapsed]);

  // Ctrl+L : déplie le chat s'il est replié et lui donne le focus.
  useShortcuts({
    focusChat: () => {
      if (collapsed) setCollapsed(false);
      else inputRef.current?.focus();
    },
  });

  const onKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
      e.preventDefault();
      void send(draft);
    }
  };

  const clear = () => {
    invoke("clear_chat", { projectId })
      .then(() => reloadChat(key))
      .catch((e: unknown) => toast.error(`${t("chat.clearFailed")} : ${errMsg(e)}`));
  };

  const state: OrchestratorState = status?.state ?? "none";
  // Échanges depuis le dernier séparateur : seulement alors « Nouvelle demande » a un sens.
  const sinceSep = messages.slice(messages.map((x) => x.kind).lastIndexOf("separator") + 1);
  const canRestart = state !== "running" && sinceSep.some((x) => x.role === "user" || x.role === "orchestrator");

  const newRequest = async (stopAgents: boolean) => {
    setRestarting(true);
    try {
      await invoke("new_request", { projectId, stopAgents });
      setConfirmStop(false);
      await Promise.all([reloadChat(key), orchestratorRes.reload(projectId)]);
    } catch (e) {
      if (errMsg(e) === "agents-running") setConfirmStop(true);
      else toast.error(`${t("chat.newRequest.failed")} : ${errMsg(e)}`);
    } finally {
      setRestarting(false);
    }
  };

  if (collapsed && !embedded) {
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
    <aside
      className={embedded ? "chat chat--embedded" : "chat"}
      aria-label={t("chat.region")}
      style={embedded ? undefined : { width: pane.size, flexBasis: pane.size }}
    >
      {!embedded && <Splitter pane={pane} orientation="vertical" label={t("panes.chat")} />}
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
        {!embedded && (
          <button type="button" className="icon-btn" aria-label={t("chat.collapse")} title={t("chat.collapse")} onClick={toggle}>
            <PanelLeftClose size={15} aria-hidden="true" />
          </button>
        )}
      </header>
      {thread !== null && (
        <p className="chat-thread small" data-testid="chat-thread" aria-label={t("chat.thread.label")}>
          <RoleIcon role="orchestrator" size={12} />
          <strong>{thread.name}</strong>
          <span className={`dot dot--${thread.state === "ended" ? "none" : thread.state}`} aria-hidden="true" />
          {thread.state === "ended" ? t("chat.thread.ended") : t(stateLabelKey(thread.state))}
        </p>
      )}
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
          {messages.map((m) =>
            m.kind === "separator" ? (
              <li key={m.id} className="chat-sep" data-testid="chat-sep">
                <span>{t("chat.newRequest.separator")}</span>
                <span className="mono">
                  {new Date(m.createdAt).toLocaleTimeString(i18n.language, { hour: "2-digit", minute: "2-digit" })}
                </span>
              </li>
            ) : m.role === "event" ? (
              <EventLine key={m.id} m={m} onSelectAgent={onSelectAgent} />
            ) : (
              // Une demande reste sans réponse tant qu'aucun message de l'utilisateur ne la suit.
              <Bubble key={m.id} m={m} />
            ),
          )}
          <RecipeCard projectId={projectId} onOpenTerminal={onOpenTerminal} />
          {canRestart && (
            <li className="chat-newreq">
              {confirmStop ? (
                <>
                  <span>{t("chat.newRequest.agentsRunning")}</span>
                  <button type="button" className="btn btn--soft btn--sm" disabled={restarting} onClick={() => void newRequest(true)}>
                    {t("chat.newRequest.yes")}
                  </button>
                  <button type="button" className="btn btn--soft btn--sm" disabled={restarting} onClick={() => setConfirmStop(false)}>
                    {t("chat.newRequest.cancel")}
                  </button>
                </>
              ) : (
                <button
                  type="button"
                  className="btn btn--soft btn--sm"
                  data-tip={t("chat.newRequest.tip")}
                  disabled={restarting}
                  onClick={() => void newRequest(false)}
                >
                  {t("chat.newRequest.button")}
                </button>
              )}
            </li>
          )}
        </ul>
      )}
      <form
        className="chat-form"
        onDragOver={(e) => {
          if (e.dataTransfer.types.includes("Files")) e.preventDefault();
        }}
        onDrop={onDrop}
        onSubmit={(e) => {
          e.preventDefault();
          void send(draft);
        }}
      >
        {error !== "" && <p role="alert" className="alert alert--inline">{error}</p>}
        {images.length > 0 && (
          <ul className="chat-drafts" aria-label={t("chat.imageAlt")}>
            {images.map((i) => (
              <li key={i.id} className="chat-draft">
                <img className="chat-thumb" src={i.url} alt={t("chat.imageAlt")} />
                <button
                  type="button"
                  className="chat-draft-x"
                  aria-label={t("chat.removeImage")}
                  title={t("chat.removeImage")}
                  onClick={() => setImages((cur) => cur.filter((x) => x.id !== i.id))}
                >
                  <X size={11} aria-hidden="true" />
                </button>
              </li>
            ))}
          </ul>
        )}
        <div className="chat-input-row">
          <input
            ref={fileRef}
            type="file"
            accept={IMAGE_TYPES.join(",")}
            multiple
            hidden
            data-testid="chat-file"
            onChange={(e) => {
              void addFiles(Array.from(e.target.files ?? []));
              e.target.value = "";
            }}
          />
          <button
            type="button"
            className="icon-btn"
            aria-label={t("chat.attach")}
            title={t("chat.attach")}
            disabled={sending || images.length >= MAX_IMAGES}
            onClick={() => fileRef.current?.click()}
          >
            <Paperclip size={14} aria-hidden="true" />
          </button>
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
            onPaste={onPaste}
          />
          <PresetMenu projectId={projectId} disabled={sending} />
          <button
            type="submit"
            className="btn btn--primary chat-send"
            disabled={sending || (draft.trim() === "" && images.length === 0)}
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
