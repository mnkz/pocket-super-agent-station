import { useNullableDraft } from "../hooks/useDraft";
import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { ask } from "@tauri-apps/plugin-dialog";
import { useTranslation } from "react-i18next";
import { BookText, Check, ChevronDown, ChevronRight, Lightbulb, Pencil, RefreshCw, Save, X } from "lucide-react";
import { errMsg } from "../hooks/resource";
import { useToast } from "../hooks/useToast";
import {
  RULE_FILES,
  lessonsRes,
  rulesRes,
  type FileDiff,
  type Lesson,
  type RuleFile,
} from "../hooks/rules";

interface Props {
  projectId: number;
}

/** Estimation grossière : caractères / 4 (même règle que le backend). */
const estimateTokens = (text: string): number => Math.ceil([...text].length / 4);

export function DiffBlock({ d }: { d: FileDiff }) {
  const { t } = useTranslation();
  return (
    <div className="rules-diff" data-testid={`rules-diff-${d.file}`}>
      <div className="rules-diff-head">
        <strong className="mono">{d.file}</strong>
        <span className="muted small">
          {d.created ? t("rules.diffCreated") : d.changed ? t("rules.diffChanged", { line: d.line }) : t("rules.diffSame")}
        </span>
      </div>
      {d.changed && (
        <pre className="rules-diff-lines mono small">
          {d.removed.map((l, i) => (
            <span key={`r${i}`} className="del">{`− ${l}\n`}</span>
          ))}
          {d.added.map((l, i) => (
            <span key={`a${i}`} className="add">{`+ ${l}\n`}</span>
          ))}
        </pre>
      )}
    </div>
  );
}

function LessonRow({ l, locked, onDone }: { l: Lesson; locked: boolean; onDone: () => void }) {
  const { t } = useTranslation();
  const toast = useToast();
  const [editing, setEditing] = useState<boolean>(false);
  const [text, setText] = useState<string>(l.text);
  const [busy, setBusy] = useState<boolean>(false);

  const run = async (cmd: "accept_lesson" | "reject_lesson", args: Record<string, unknown>) => {
    setBusy(true);
    try {
      await invoke<Lesson>(cmd, args);
      onDone();
    } catch (e) {
      toast.error(`${t("rules.lessonFailed")} : ${errMsg(e)}`);
    } finally {
      setBusy(false);
    }
  };

  return (
    <li className="lesson" data-testid="lesson-row">
      <div className="lesson-main">
        <Lightbulb size={14} aria-hidden="true" className="lesson-icon" />
        <div className="lesson-text">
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
        </div>
      </div>
      <div className="lesson-actions">
        <button
          type="button"
          className="btn btn--soft"
          disabled={busy || locked || (editing && text.trim() === "")}
          data-testid="lesson-accept"
          onClick={() => void run("accept_lesson", { id: l.id, text: editing ? text : null })}
        >
          <Check size={14} aria-hidden="true" />
          {t("rules.accept")}
        </button>
        {!editing && (
          <button type="button" className="btn btn--ghost" disabled={busy || locked} data-testid="lesson-modify" onClick={() => setEditing(true)}>
            <Pencil size={14} aria-hidden="true" />
            {t("rules.modify")}
          </button>
        )}
        <button
          type="button"
          className="btn btn--ghost"
          disabled={busy}
          data-testid="lesson-reject"
          onClick={() => void run("reject_lesson", { id: l.id })}
        >
          <X size={14} aria-hidden="true" />
          {t("rules.reject")}
        </button>
      </div>
    </li>
  );
}

/** Règles du projet : éditeur, synchronisation vers le dépôt et leçons proposées par les agents. */
function RulesPanel({ projectId }: Props) {
  const { t } = useTranslation();
  const toast = useToast();
  const info = rulesRes.use(projectId);
  const lessons = lessonsRes.use(projectId).data ?? [];
  const pending = lessons.filter((l) => l.status === "pending");
  const [open, setOpen] = useState<boolean | null>(null);
  const isOpen = open ?? pending.length > 0;
  const [draft, setDraft] = useNullableDraft(`rules:${projectId}`);
  const [saving, setSaving] = useState<boolean>(false);
  const [files, setFiles] = useState<RuleFile[]>(["AGENTS.md", "CLAUDE.md"]);
  const [preview, setPreview] = useState<FileDiff[] | null>(null);
  const [busy, setBusy] = useState<boolean>(false);

  useEffect(() => {
    const un = listen<number>("chat-changed", (e) => {
      if (e.payload === projectId) void lessonsRes.reload(projectId);
    });
    return () => {
      void un.then((fn) => fn());
    };
  }, [projectId]);

  const saved = info.data?.text ?? "";
  const text = draft ?? saved;
  const dirty = draft !== null && draft !== saved;

  const save = async (): Promise<boolean> => {
    if (!dirty) return true;
    setSaving(true);
    try {
      await invoke<void>("rules_save", { projectId, text });
      await rulesRes.reload(projectId);
      setDraft(null);
      return true;
    } catch (e) {
      toast.error(`${t("rules.saveFailed")} : ${errMsg(e)}`);
      return false;
    } finally {
      setSaving(false);
    }
  };

  const showPreview = async () => {
    setBusy(true);
    try {
      if (!(await save())) return;
      setPreview(await invoke<FileDiff[]>("rules_sync_preview", { projectId, files }));
    } catch (e) {
      toast.error(`${t("rules.syncFailed")} : ${errMsg(e)}`);
    } finally {
      setBusy(false);
    }
  };

  const apply = async () => {
    if (preview === null) return;
    const todo = preview.filter((d) => d.changed);
    if (todo.length === 0) {
      setPreview(null);
      return;
    }
    if (!(await ask(t("rules.confirmSync", { files: todo.map((d) => d.file).join(", ") }), { kind: "warning" }))) return;
    setBusy(true);
    try {
      const done = await invoke<string[]>("rules_sync", { projectId, files: todo.map((d) => d.file) });
      toast.success(t("rules.synced", { count: done.length }));
      setPreview(null);
      await rulesRes.reload(projectId);
    } catch (e) {
      toast.error(`${t("rules.syncFailed")} : ${errMsg(e)}`);
    } finally {
      setBusy(false);
    }
  };

  const toggleFile = (f: RuleFile) => {
    setPreview(null);
    setFiles((cur) => (cur.includes(f) ? cur.filter((x) => x !== f) : [...cur, f]));
  };

  const lessonDone = () => {
    void lessonsRes.reload(projectId);
    void rulesRes.reload(projectId);
  };

  return (
    <section className="usage rules" aria-label={t("rules.title")} data-testid="rules-panel">
      <div className="usage-head">
        <button
          type="button"
          className="usage-toggle"
          aria-expanded={isOpen}
          aria-controls="rules-body"
          title={t("rules.toggle")}
          onClick={() => setOpen(!isOpen)}
        >
          {isOpen ? <ChevronDown size={14} aria-hidden="true" /> : <ChevronRight size={14} aria-hidden="true" />}
          <BookText size={16} aria-hidden="true" />
          <h2 className="usage-title">{t("rules.title")}</h2>
          {pending.length > 0 && (
            <span className="count-badge" data-testid="lessons-badge" title={t("rules.pendingHint", { count: pending.length })}>
              {pending.length}
            </span>
          )}
        </button>
      </div>
      {isOpen && (
        <div id="rules-body" className="usage-body">
          <p className="muted small">{t("rules.intro")}</p>
          <label className="field">
            <span>{t("rules.editor")}</span>
            <textarea
              className="rules-editor mono"
              rows={9}
              value={text}
              spellCheck={false}
              data-testid="rules-editor"
              placeholder={t("rules.placeholder")}
              onChange={(e) => setDraft(e.target.value)}
            />
          </label>
          <div className="rules-bar">
            <span className="mono small muted" data-testid="rules-tokens">
              {t("rules.tokens", { count: estimateTokens(text) })}
            </span>
            <button
              type="button"
              className="btn btn--soft"
              disabled={!dirty || saving}
              data-testid="rules-save"
              onClick={() => void save()}
            >
              <Save size={14} aria-hidden="true" />
              {t("rules.save")}
            </button>
            {dirty && <span className="muted small">{t("rules.unsaved")}</span>}
          </div>

          <h3 className="usage-h">{t("rules.syncTitle")}</h3>
          <p className="muted small">{t("rules.syncHint")}</p>
          <div className="rules-files" role="group" aria-label={t("rules.syncTitle")}>
            {RULE_FILES.map((f) => (
              <label key={f} className="bench-check">
                <input type="checkbox" checked={files.includes(f)} data-testid={`rules-file-${f}`} onChange={() => toggleFile(f)} />
                <span className="mono">{f}</span>
                {info.data?.synced.includes(f) === true && <span className="tag">{t("rules.hasBlock")}</span>}
              </label>
            ))}
          </div>
          <div className="rules-bar">
            <button
              type="button"
              className="btn btn--soft"
              disabled={busy || files.length === 0}
              data-testid="rules-sync"
              onClick={() => void showPreview()}
            >
              <RefreshCw size={14} aria-hidden="true" />
              {t("rules.sync")}
            </button>
          </div>
          {preview !== null && (
            <div className="rules-preview" data-testid="rules-preview">
              <h4 className="usage-h">{t("rules.previewTitle")}</h4>
              {preview.map((d) => (
                <DiffBlock key={d.file} d={d} />
              ))}
              <div className="rules-bar">
                <button
                  type="button"
                  className="btn btn--primary"
                  disabled={busy || preview.every((d) => !d.changed)}
                  data-testid="rules-apply"
                  onClick={() => void apply()}
                >
                  {t("rules.apply")}
                </button>
                <button type="button" className="btn btn--ghost" onClick={() => setPreview(null)}>
                  {t("rules.cancel")}
                </button>
                {preview.every((d) => !d.changed) && <span className="muted small">{t("rules.nothingToDo")}</span>}
              </div>
            </div>
          )}

          <h3 className="usage-h">{t("rules.lessonsTitle")}</h3>
          {pending.length === 0 ? (
            <p className="muted small">{t("rules.lessonsEmpty")}</p>
          ) : (
            <>
              {dirty && <p className="muted small">{t("rules.saveFirst")}</p>}
              <ul className="lessons" data-testid="lessons-list">
                {pending.map((l) => (
                  <LessonRow key={l.id} l={l} locked={dirty} onDone={lessonDone} />
                ))}
              </ul>
            </>
          )}
        </div>
      )}
    </section>
  );
}

export default RulesPanel;
