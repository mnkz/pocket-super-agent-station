import { useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import {
  Check,
  CircleHelp,
  GitMerge,
  Lightbulb,
  Loader2,
  Pencil,
  RotateCcw,
  ShieldCheck,
  ShieldQuestion,
  SquareTerminal,
  TriangleAlert,
  X,
} from "lucide-react";
import { chatRes, type ChatMessage } from "../hooks/chat";
import { useDecisions, type Decision, type DecisionFocus } from "../hooks/decisions";
import { useDraft, useNullableDraft } from "../hooks/useDraft";
import { errMsg } from "../hooks/resource";
import { lessonsRes, rulesRes, type Lesson } from "../hooks/rules";
import { useTrust } from "../hooks/trust";
import { useToast } from "../hooks/useToast";
import type { ResumeApi } from "../hooks/resume";

/** Réponse rapide à la demande d'un agent : boutons des options proposées et saisie libre. */
export function AskReply({ projectId, agentId, messageId, options, always, compact = false }: {
  projectId: number;
  agentId: number;
  messageId: number;
  options: string[];
  always: boolean;
  /** Boutons seulement (le chat a déjà sa zone de saisie). */
  compact?: boolean;
}) {
  const { t } = useTranslation();
  const toast = useToast();
  const [text, setText, clearText] = useDraft(`ask:${messageId}`);
  const [busy, setBusy] = useState<boolean>(false);
  const send = (value: string, remember = false) => {
    const v = value.trim();
    if (v === "" || busy) return;
    setBusy(true);
    invoke<ChatMessage>("answer_ask", { projectId, agentId, text: v, messageId, always: remember })
      .then(() => clearText())
      .catch((e: unknown) => toast.error(`${t("chat.answerFailed")} : ${errMsg(e)}`))
      .finally(() => setBusy(false));
  };
  return (
    <div className="ask-reply" data-testid="ask-reply">
      {(options.length > 0 || always) && (
        <div className="ask-options">
          {options.map((o) => (
            <button key={o} type="button" className="btn btn--soft btn--sm" disabled={busy} onClick={() => send(o)}>
              {o}
            </button>
          ))}
          {always && (
            <button type="button" className="btn btn--soft btn--sm" disabled={busy} onClick={() => send("oui", true)}>
              {t("chat.alwaysYes")}
            </button>
          )}
        </div>
      )}
      {!compact && <form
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
      </form>}
    </div>
  );
}

/** Leçon proposée par un agent : accepter, modifier puis accepter, ou rejeter. */
function LessonActions({ l }: { l: Lesson }) {
  const { t } = useTranslation();
  const toast = useToast();
  const [editing, setEditing] = useState<boolean>(false);
  const [text, setText] = useState<string>(l.text);
  const [busy, setBusy] = useState<boolean>(false);
  // Accepter écrit dans les règles : on attend que l'éditeur de règles n'ait plus de modification en cours.
  const [draft] = useNullableDraft(`rules:${l.projectId}`);
  const saved = rulesRes.use(l.projectId).data?.text ?? "";
  const locked = draft !== null && draft !== saved;

  const run = async (cmd: "accept_lesson" | "reject_lesson", args: Record<string, unknown>) => {
    setBusy(true);
    try {
      await invoke<Lesson>(cmd, args);
      void lessonsRes.reload(l.projectId);
      void rulesRes.reload(l.projectId);
    } catch (e) {
      toast.error(`${t("rules.lessonFailed")} : ${errMsg(e)}`);
    } finally {
      setBusy(false);
    }
  };

  return (
    <>
      <div className="decision-body">
        {editing ? (
          <textarea
            rows={2}
            value={text}
            aria-label={t("rules.lessonEdit")}
            data-testid="lesson-edit"
            onChange={(e) => setText(e.target.value)}
          />
        ) : (
          <span data-testid="lesson-text">{l.text}</span>
        )}
        <span className="muted small">
          {t("rules.lessonFrom", { name: l.agentName ?? t("rules.lessonUnknownAgent") })}
          {l.reason !== null && ` · ${l.reason}`}
        </span>
        {locked && <span className="muted small">{t("rules.saveFirst")}</span>}
      </div>
      <div className="decision-actions">
        <button
          type="button"
          className="btn btn--soft btn--sm"
          disabled={busy || locked || (editing && text.trim() === "")}
          data-testid="lesson-accept"
          onClick={() => void run("accept_lesson", { id: l.id, text: editing ? text : null })}
        >
          <Check size={14} aria-hidden="true" /> {t("rules.accept")}
        </button>
        {!editing && (
          <button type="button" className="btn btn--ghost btn--sm" disabled={busy || locked} data-testid="lesson-modify" onClick={() => setEditing(true)}>
            <Pencil size={14} aria-hidden="true" /> {t("rules.modify")}
          </button>
        )}
        <button type="button" className="btn btn--ghost btn--sm" disabled={busy} data-testid="lesson-reject" onClick={() => void run("reject_lesson", { id: l.id })}>
          <X size={14} aria-hidden="true" /> {t("rules.reject")}
        </button>
      </div>
    </>
  );
}

interface Props {
  projectId: number;
  resume: ResumeApi;
  onOpenTerminal: (sessionId: number) => void;
  onOpenDiff: (agentId: number) => void;
  focus: DecisionFocus | null;
}

/** Fil des décisions : tout ce qui attend l'utilisateur dans le projet, une carte par élément. */
function DecisionCards({ projectId, resume, onOpenTerminal, onOpenDiff, focus }: Props) {
  const { t } = useTranslation();
  const all = useDecisions(projectId);
  // Les questions des agents se traitent dans le chat, à gauche : la vue projet ne les répète pas.
  const decisions = useMemo(() => all.filter((d) => d.kind !== "ask"), [all]);
  const trust = useTrust();
  const messages = chatRes.use(projectId).data ?? [];
  const listRef = useRef<HTMLUListElement>(null);

  // Notification ou cloche : on fait défiler jusqu'à la carte demandée (sinon la première) et on la met en évidence.
  const seq = focus?.seq ?? 0;
  const ready = all.length > 0;
  const done = useRef<number>(0);
  useEffect(() => {
    if (seq === 0 || seq === done.current || !ready) return;
    done.current = seq;
    // Question d'agent : elle vit dans le chat, on y fait défiler jusqu'à son message.
    const ask = all.find((d) => d.kind === "ask" && d.messageId === focus?.messageId);
    if (ask !== undefined) {
      const msg = document.querySelector(`[data-msg="${ask.kind === "ask" ? ask.messageId : 0}"]`);
      msg?.scrollIntoView({ block: "center" });
      msg?.classList.add("decision--lit");
      window.setTimeout(() => msg?.classList.remove("decision--lit"), 2500);
      return;
    }
    const id = decisions[0]?.id ?? null;
    if (id === null) return;
    const el = listRef.current?.querySelector(`[data-decision="${id}"]`);
    el?.scrollIntoView({ block: "center" });
    // Mise en évidence directe sur l'élément : pas d'état React pour un effet de 2,5 s.
    el?.classList.add("decision--lit");
    window.setTimeout(() => el?.classList.remove("decision--lit"), 2500);
  }, [seq, ready, all, decisions, focus?.messageId]);

  if (decisions.length === 0) return null;

  const card = (d: Decision) => {
    switch (d.kind) {
      case "ask": {
        const m = messages.find((x) => x.id === d.messageId);
        return (
          <>
            <span className="decision-title">
              <CircleHelp size={14} aria-hidden="true" /> {t("decisions.asks", { name: d.agentName })}
            </span>
            <div className="decision-body">{d.text}</div>
            <AskReply
              projectId={projectId}
              agentId={d.agentId}
              messageId={d.messageId}
              options={m?.meta?.options ?? []}
              always={m?.meta?.key !== undefined}
            />
          </>
        );
      }
      case "trust":
        return (
          <>
            <span className="decision-title">
              <ShieldQuestion size={14} aria-hidden="true" /> {t("decisions.trust", { name: d.agentName })}
            </span>
            <span className="muted small">{t("trust.hint")}</span>
            <div className="decision-actions">
              <button type="button" className="btn btn--primary btn--sm" disabled={trust.busy} onClick={() => void trust.accept(projectId, d.sessionId)}>
                <ShieldCheck size={13} aria-hidden="true" /> {t("trust.button")}
              </button>
              <button type="button" className="btn btn--soft btn--sm" onClick={() => onOpenTerminal(d.sessionId)}>
                <SquareTerminal size={13} aria-hidden="true" /> {t("decisions.openTerminal")}
              </button>
            </div>
          </>
        );
      case "permission": {
        const sessionId = d.sessionId;
        return (
          <>
            <span className="decision-title">
              <ShieldQuestion size={14} aria-hidden="true" /> {t("decisions.permission", { name: d.agentName })}
            </span>
            <span className="muted small">{t("mission.permission")}</span>
            {sessionId !== null && (
              <div className="decision-actions">
                <button type="button" className="btn btn--soft btn--sm" onClick={() => onOpenTerminal(sessionId)}>
                  <SquareTerminal size={13} aria-hidden="true" /> {t("decisions.openTerminal")}
                </button>
              </div>
            )}
          </>
        );
      }
      case "conflict":
        return (
          <>
            <span className="decision-title">
              <GitMerge size={14} aria-hidden="true" /> {t("decisions.conflict", { a: d.nameA, b: d.nameB })}
            </span>
            <span className="mono small muted">{d.files.slice(0, 5).join(", ")}{d.files.length > 5 ? ` +${d.files.length - 5}` : ""}</span>
            <div className="decision-actions">
              <button type="button" className="btn btn--soft btn--sm" onClick={() => onOpenDiff(d.agentA)}>
                {t("decisions.viewDiff", { name: d.nameA })}
              </button>
              <button type="button" className="btn btn--soft btn--sm" onClick={() => onOpenDiff(d.agentB)}>
                {t("decisions.viewDiff", { name: d.nameB })}
              </button>
            </div>
          </>
        );
      case "resume":
        return (
          <>
            <span className="decision-title">
              <TriangleAlert size={14} aria-hidden="true" /> {t("resume.banner", { count: d.agentIds.length })}
            </span>
            <span className="muted small">{t("resume.bannerHint")}</span>
            <div className="decision-actions">
              <button type="button" className="btn btn--primary btn--sm" data-testid="resume-all" disabled={resume.busy} onClick={() => void resume.all()}>
                {resume.busy ? <Loader2 size={13} className="spin" aria-hidden="true" /> : <RotateCcw size={13} aria-hidden="true" />} {t("resume.all")}
              </button>
            </div>
          </>
        );
      case "lesson":
        return (
          <>
            <span className="decision-title">
              <Lightbulb size={14} aria-hidden="true" /> {t("decisions.lesson")}
            </span>
            <LessonActions l={d.lesson} />
          </>
        );
    }
  };

  return (
    <section className="decisions" aria-label={t("decisions.title")} data-testid="decisions">
      <h2 className="decisions-title">
        {t("decisions.title")} <span className="count-badge" data-testid="decisions-count">{decisions.length}</span>
      </h2>
      <ul className="decisions-list" ref={listRef}>
        {decisions.map((d) => (
          <li
            key={d.id}
            className={`decision decision--${d.kind}`}
            data-decision={d.id}
            data-testid="decision-card"
          >
            {card(d)}
          </li>
        ))}
      </ul>
    </section>
  );
}

export default DecisionCards;
