import { useDraft } from "../hooks/useDraft";
import Splitter, { usePaneSize } from "./Splitter";
import { Fragment, useCallback, useEffect, useMemo, useRef, useState, type MouseEvent } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useTranslation } from "react-i18next";
import { KeyRound, Loader2, MessageSquarePlus, ScanSearch, Send, Trash2 } from "lucide-react";
import { clisRes, launchable } from "../hooks/data";
import type { DiffComment } from "../hooks/conflicts";
import { errMsg } from "../hooks/resource";
import { useToast } from "../hooks/useToast";
import { agentSecretScan, type SecretFinding } from "../hooks/secrets";

type FileStatus = "added" | "modified" | "deleted" | "renamed";

interface FileDiff {
  path: string;
  status: FileStatus;
  insertions: number;
  deletions: number;
  patch: string;
  truncated: boolean;
}

interface SendOutcome {
  mode: "terminal" | "relaunched" | "needsRelaunch";
  count: number;
}

interface Props {
  agentId: number;
  agentName: string;
  /** CLI de l'agent : le relecteur en prend une autre si possible. */
  cliId: string | null;
  /** Vrai pour un agent relecteur (il n'est pas relu à son tour). */
  isReviewer: boolean;
  refreshKey: number;
  /** Largeur de l'espace agent : borne la colonne des fichiers. */
  drawerWidth: number;
  /** « diff » : fichiers et patch ; « review » : relecture, commentaires envoyés et secrets. */
  mode?: "diff" | "review";
}

const STATUS_LETTER: Record<FileStatus, string> = {
  added: "A",
  modified: "M",
  deleted: "D",
  renamed: "R",
};

function lineClass(line: string): string {
  if (line.startsWith("@@")) return "dl dl--hunk";
  if (line.startsWith("+++") || line.startsWith("---")) return "dl dl--meta";
  if (line.startsWith("+")) return "dl dl--add";
  if (line.startsWith("-")) return "dl dl--del";
  return "dl";
}

interface PatchLine {
  text: string;
  /** Numéro de ligne dans la nouvelle version ; `null` pour une ligne supprimée ou un en-tête. */
  newLine: number | null;
}

/** Numérote les lignes d'un patch d'après les en-têtes `@@ -a,b +c,d @@`. */
export function numberPatch(patch: string): PatchLine[] {
  let next = 0;
  let inHunk = false;
  return patch.split("\n").map((text) => {
    const hunk = /^@@ -\d+(?:,\d+)? \+(\d+)(?:,\d+)? @@/.exec(text);
    if (hunk !== null) {
      next = Number(hunk[1]);
      inHunk = true;
      return { text, newLine: null };
    }
    if (!inHunk || text.startsWith("-") || text.startsWith("\\")) return { text, newLine: null };
    if (text === "" ) return { text, newLine: null };
    const n = next;
    next += 1;
    return { text, newLine: n };
  });
}

/** Sélection de ligne en cours par agent : survit au démontage de la vue. */
const selMemory = new Map<number, Selection>();

interface Selection {
  file: string;
  anchor: number;
  from: number;
  to: number;
}

function CommentCard({ c, onDelete }: { c: DiffComment; onDelete: (c: DiffComment) => void }) {
  const { t } = useTranslation();
  const clis = clisRes.use("all").data;
  const sourceName = clis?.find((x) => x.id === c.source)?.name ?? c.source;
  return (
    <div className={`dcomment${c.status === "sent" ? " dcomment--sent" : ""}`} data-testid="diff-comment">
      <div className="dcomment-head small">
        <span className="mono muted">
          {c.endLine > c.line ? t("diff.comments.range", { from: c.line, to: c.endLine }) : `${c.line}`}
        </span>
        {c.severity !== "" && (
          <span className={`tag sev sev--${c.severity}`}>{t(`diff.comments.severity.${c.severity}`)}</span>
        )}
        {c.source !== "" && <span className="tag">{t("diff.comments.reviewBy", { name: sourceName })}</span>}
        {c.status === "sent" && <span className="tag tag--muted">{t("diff.comments.sentTag")}</span>}
        <button
          type="button"
          className="icon-btn dcomment-del"
          aria-label={t("diff.comments.delete")}
          title={t("diff.comments.delete")}
          onClick={() => onDelete(c)}
        >
          <Trash2 size={13} aria-hidden="true" />
        </button>
      </div>
      <p className="dcomment-text">{c.text}</p>
    </div>
  );
}

/** Erreur renvoyée par le cœur quand le worktree de l'agent n'existe plus. */
const WORKTREE_GONE = "worktree_gone";

function DiffView({ agentId, agentName, cliId, isReviewer, refreshKey, drawerWidth, mode = "diff" }: Props) {
  const reviewMode = mode === "review";
  const { t } = useTranslation();
  const filesPane = usePaneSize("diffFiles", 220, 140, () => Math.max(140, Math.min(420, drawerWidth - 240)));
  const toast = useToast();
  const [files, setFiles] = useState<FileDiff[] | null>(null);
  const [selected, setSelected] = useState<string | null>(null);
  const [error, setError] = useState<string>("");
  const inflight = useRef<boolean>(false);
  const [comments, setComments] = useState<DiffComment[]>([]);
  const [sel, setSel] = useState<Selection | null>(() => selMemory.get(agentId) ?? null);
  const [draft, setDraft, clearDraft] = useDraft(`diffComment:${agentId}:${sel?.file ?? ""}:${sel?.anchor ?? 0}`);
  useEffect(() => {
    if (sel === null) selMemory.delete(agentId);
    else selMemory.set(agentId, sel);
  }, [agentId, sel]);
  const [relaunchAsk, setRelaunchAsk] = useState<boolean>(false);
  const [sending, setSending] = useState<boolean>(false);
  const [reviewOpen, setReviewOpen] = useState<boolean>(false);
  const [reviewCli, setReviewCli] = useState<string>("");
  const [reviewing, setReviewing] = useState<boolean>(false);
  const [findings, setFindings] = useState<SecretFinding[]>([]);
  const clis = clisRes.use("all").data;

  useEffect(() => {
    // Un rafraîchissement pendant un calcul lent est ignoré.
    if (inflight.current) return;
    inflight.current = true;
    invoke<FileDiff[]>("agent_diff", { agentId })
      .then((list) => {
        setFiles(list);
        setError("");
        agentSecretScan(agentId)
          .then(setFindings)
          .catch(() => setFindings([]));
      })
      .catch((e: unknown) => setError(errMsg(e)))
      .finally(() => {
        inflight.current = false;
      });
  }, [agentId, refreshKey]);

  const loadComments = useCallback(() => {
    invoke<DiffComment[]>("list_diff_comments", { agentId })
      .then(setComments)
      .catch((e: unknown) => toast.error(`${t("diff.comments.loadFailed")} : ${errMsg(e)}`));
  }, [agentId, toast, t]);

  useEffect(() => {
    loadComments();
    const unlisten = listen<number>("diff-comments-changed", (e) => {
      if (e.payload === agentId) loadComments();
    });
    return () => {
      void unlisten.then((fn) => fn());
    };
  }, [agentId, loadComments]);

  const current = files?.find((f) => f.path === selected) ?? files?.[0] ?? null;
  const numbered = useMemo(() => (current === null ? [] : numberPatch(current.patch)), [current]);
  const open = comments.filter((c) => c.status === "open");
  // Une CLI déconnectée ne peut pas relire : on ne la propose pas.
  const cliChoices = (clis ?? []).filter((c) => launchable(c) && c.auth !== "disconnected");
  const defaultReviewCli = (cliChoices.find((c) => c.id !== cliId) ?? cliChoices.find((c) => c.id === cliId))?.id ?? "";
  const chosenReviewCli = reviewCli === "" ? defaultReviewCli : reviewCli;

  const pick = (file: string, line: number, extend: boolean) => {
    setSel((cur) => {
      if (extend && cur !== null && cur.file === file) {
        return { ...cur, from: Math.min(cur.anchor, line), to: Math.max(cur.anchor, line) };
      }
      return { file, anchor: line, from: line, to: line };
    });
  };

  const onLine = (e: MouseEvent, file: string, line: number | null) => {
    if (line === null) return;
    pick(file, line, e.shiftKey);
  };

  const saveComment = () => {
    if (sel === null || draft.trim() === "") return;
    invoke<DiffComment>("add_diff_comment", {
      agentId,
      file: sel.file,
      line: sel.from,
      endLine: sel.to,
      text: draft.trim(),
    })
      .then(() => {
        setSel(null);
        clearDraft();
        loadComments();
      })
      .catch((e: unknown) => toast.error(`${t("diff.comments.failed")} : ${errMsg(e)}`));
  };

  const removeComment = (c: DiffComment) => {
    invoke("delete_diff_comment", { id: c.id, agentId })
      .then(loadComments)
      .catch((e: unknown) => toast.error(errMsg(e)));
  };

  const send = (relaunch: boolean) => {
    setSending(true);
    invoke<SendOutcome>("send_diff_comments", { agentId, relaunch })
      .then((r) => {
        if (r.mode === "needsRelaunch") {
          setRelaunchAsk(true);
          return;
        }
        setRelaunchAsk(false);
        toast.success(t("diff.comments.sentToast", { count: r.count, name: agentName }));
        loadComments();
      })
      .catch((e: unknown) => toast.error(`${t("diff.comments.failed")} : ${errMsg(e)}`))
      .finally(() => setSending(false));
  };

  const startReview = () => {
    setReviewing(true);
    invoke<{ name: string }>("start_review", { agentId, cliId: chosenReviewCli === "" ? null : chosenReviewCli })
      .then((a) => {
        setReviewOpen(false);
        toast.success(t("diff.review.started", { name: a.name }));
      })
      .catch((e: unknown) => toast.error(`${t("diff.review.failed")} : ${errMsg(e)}`))
      .finally(() => setReviewing(false));
  };

  const fileCount = (path: string) => comments.filter((c) => c.file === path).length;

  return (
    <div className="diff-view" aria-label={t("diff.title", { name: agentName })} aria-busy={files === null && error === ""}>
      <header className="drawer-head drawer-head--sub">
        <div className="drawer-actions">
          {reviewMode && files !== null && files.length > 0 && !isReviewer && (
            <button
              type="button"
              className="btn btn--soft btn--sm"
              aria-expanded={reviewOpen}
              title={t("diff.review.hint")}
              data-testid="review-open"
              onClick={() => setReviewOpen((v) => !v)}
            >
              <ScanSearch size={14} aria-hidden="true" /> {t("diff.review.button")}
            </button>
          )}
          <button
            type="button"
            className="btn btn--primary btn--sm"
            disabled={open.length === 0 || sending}
            title={t("diff.comments.sendHint")}
            data-testid="comments-send"
            onClick={() => send(false)}
          >
            {sending ? <Loader2 size={14} className="spin" aria-hidden="true" /> : <Send size={14} aria-hidden="true" />}{" "}
            {t("diff.comments.send")}
            {open.length > 0 && <span className="mono"> ({open.length})</span>}
          </button>
        </div>
      </header>
      {reviewMode && reviewOpen && (
        <div className="drawer-strip" role="group" aria-label={t("diff.review.button")}>
          <label className="field field--inline">
            <span>{t("diff.review.cli")}</span>
            <select
              value={chosenReviewCli}
              data-testid="review-cli"
              onChange={(e) => setReviewCli(e.target.value)}
            >
              {cliChoices.map((c) => (
                <option key={c.id} value={c.id}>
                  {c.name}
                </option>
              ))}
            </select>
          </label>
          <span className="muted small">
            {chosenReviewCli !== "" && chosenReviewCli !== cliId ? t("diff.review.differentCli") : t("diff.review.sameCli")}
          </span>
          <button
            type="button"
            className="btn btn--primary btn--sm"
            disabled={reviewing || chosenReviewCli === ""}
            data-testid="review-start"
            onClick={startReview}
          >
            {reviewing && <Loader2 size={14} className="spin" aria-hidden="true" />} {t("diff.review.start")}
          </button>
        </div>
      )}
      {reviewMode && relaunchAsk && (
        <div className="drawer-strip" role="alert" data-testid="relaunch-ask">
          <span>{t("diff.comments.relaunchAsk", { name: agentName })}</span>
          <button type="button" className="btn btn--primary btn--sm" disabled={sending} onClick={() => send(true)}>
            {t("diff.comments.relaunch")}
          </button>
          <button type="button" className="btn btn--ghost btn--sm" onClick={() => setRelaunchAsk(false)}>
            {t("diff.comments.cancel")}
          </button>
        </div>
      )}
      {findings.length > 0 && (
        <div className="drawer-strip secret-strip" role="alert" data-testid="secret-findings">
          <KeyRound size={14} aria-hidden="true" />
          <strong>{t("diff.secrets.title")}</strong>
          <ul className="secret-list">
            {findings.map((f, i) => (
              <li key={`${f.file}:${f.line}:${f.kind}:${i}`} className="mono small" data-testid="secret-finding">
                <button
                  type="button"
                  className="linklike"
                  onClick={() => {
                    setSelected(f.file);
                    setSel(null);
                  }}
                >
                  {f.file}:{f.line}
                </button>{" "}
                {t(`diff.secrets.kind.${f.kind}`)}
                {f.name !== null && ` (${f.name})`} {f.masked}
              </li>
            ))}
          </ul>
          <span className="muted small">{t("diff.secrets.hint")}</span>
        </div>
      )}
      {reviewMode && comments.length > 0 && (
        <ul className="agent-review-comments" aria-label={t("agentSpace.comments")} data-testid="review-comments">
          {comments.map((c) => (
            <li key={c.id}>
              <span className="mono small muted">{c.file}:{c.line}</span>
              <CommentCard c={c} onDelete={removeComment} />
            </li>
          ))}
        </ul>
      )}
      {reviewMode && comments.length === 0 && files !== null && <p className="muted pad">{t("agentSpace.noComments")}</p>}
      {error === WORKTREE_GONE && <p className="muted pad" role="status">{t("diff.cleaned")}</p>}
      {error !== "" && error !== WORKTREE_GONE && <p role="alert" className="alert">{`${t("diff.loadFailed")} : ${error}`}</p>}
      {files === null && error === "" && (
        <p className="busy-note pad" role="status">
          <Loader2 size={13} className="spin" aria-hidden="true" /> {t("diff.loading")}
        </p>
      )}
      {!reviewMode && files !== null && files.length === 0 && <p className="muted pad">{t("diff.empty")}</p>}
      {!reviewMode && files !== null && files.length > 0 && (
        <div className="drawer-body" style={{ gridTemplateColumns: `${filesPane.size}px minmax(0, 1fr)` }}>
          <Splitter
            pane={filesPane}
            orientation="vertical"
            label={t("panes.diffFiles")}
            style={{ left: filesPane.size - 3, right: "auto" }}
          />
          <ul aria-label={t("diff.files")} className="diff-files">
            {files.map((f) => (
              <li key={f.path}>
                <button
                  type="button"
                  className="diff-file"
                  aria-pressed={current?.path === f.path}
                  onClick={() => {
                    setSelected(f.path);
                    setSel(null);
                  }}
                  title={`${t(`diff.status.${f.status}`)} · ${f.path}`}
                >
                  <span className={`fstatus fstatus--${f.status}`}>{STATUS_LETTER[f.status]}</span>
                  <span className="diff-path mono">{f.path}</span>
                  <span className="diff-counts mono">
                    {findings.some((x) => x.file === f.path) && (
                      <KeyRound
                        size={12}
                        className="secret-badge"
                        role="img"
                        aria-label={t("diff.secrets.fileBadge")}
                        data-testid="secret-badge"
                      />
                    )}
                    {fileCount(f.path) > 0 && <span className="diff-ccount">{fileCount(f.path)}</span>}
                    <span className="add">+{f.insertions}</span> <span className="del">−{f.deletions}</span>
                  </span>
                </button>
              </li>
            ))}
          </ul>
          <div className="diff-patch">
            {current === null ? (
              <p className="muted pad">{t("diff.selectFile")}</p>
            ) : (
              <>
                {current.truncated && (
                  <p role="status" className="alert alert--warn">
                    {t("diff.truncated")}
                  </p>
                )}
                <p className="muted small diff-hint">
                  <MessageSquarePlus size={12} aria-hidden="true" /> {t("diff.comments.hint")}
                </p>
                <pre className="patch mono">
                  {numbered.map(({ text, newLine }, i) => {
                    const here =
                      newLine === null
                        ? []
                        : comments.filter((c) => c.file === current.path && c.endLine === newLine);
                    const inSel =
                      sel !== null && sel.file === current.path && newLine !== null && newLine >= sel.from && newLine <= sel.to;
                    const composer = sel !== null && sel.file === current.path && newLine === sel.to;
                    return (
                      <Fragment key={i}>
                        <div
                          className={`${lineClass(text)}${newLine !== null ? " dl--pick" : ""}${inSel ? " dl--sel" : ""}`}
                          data-line={newLine ?? undefined}
                          onClick={(e) => onLine(e, current.path, newLine)}
                        >
                          {newLine !== null ? (
                            <button
                              type="button"
                              className="dl-gutter"
                              aria-label={t("diff.comments.gutter", { line: newLine })}
                              title={t("diff.comments.gutter", { line: newLine })}
                            >
                              {newLine}
                            </button>
                          ) : (
                            <span className="dl-gutter" aria-hidden="true" />
                          )}
                          <span className="dl-text">{text === "" ? " " : text}</span>
                        </div>
                        {here.map((c) => (
                          <CommentCard key={c.id} c={c} onDelete={removeComment} />
                        ))}
                        {composer && sel !== null && (
                          <div className="dcomposer" data-testid="diff-composer">
                            <span className="small muted mono">
                              {sel.to > sel.from ? t("diff.comments.range", { from: sel.from, to: sel.to }) : sel.from}
                            </span>
                            <textarea
                              autoFocus
                              rows={3}
                              value={draft}
                              placeholder={t("diff.comments.placeholder")}
                              aria-label={t("diff.comments.placeholder")}
                              onChange={(e) => setDraft(e.target.value)}
                              onKeyDown={(e) => {
                                if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) saveComment();
                                if (e.key === "Escape") {
                                  e.stopPropagation();
                                  setSel(null);
                                }
                              }}
                            />
                            <div className="dcomposer-actions">
                              <button
                                type="button"
                                className="btn btn--primary btn--sm"
                                disabled={draft.trim() === ""}
                                data-testid="comment-save"
                                onClick={saveComment}
                              >
                                {t("diff.comments.save")}
                              </button>
                              <button type="button" className="btn btn--ghost btn--sm" onClick={() => setSel(null)}>
                                {t("diff.comments.cancel")}
                              </button>
                            </div>
                          </div>
                        )}
                      </Fragment>
                    );
                  })}
                </pre>
              </>
            )}
          </div>
        </div>
      )}
    </div>
  );
}

export default DiffView;
