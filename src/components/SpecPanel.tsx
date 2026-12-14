import { useDraft } from "../hooks/useDraft";
import { useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { useTranslation } from "react-i18next";
import { Check, ChevronDown, ChevronRight, FileText, Loader2 } from "lucide-react";
import { errMsg } from "../hooks/resource";
import { useToast } from "../hooks/useToast";
import {
  SPEC_STEPS,
  specClose,
  specRequestChanges,
  specRes,
  specValidate,
  type SpecStage,
  type SpecView,
} from "../hooks/spec";
import { stationRes } from "../hooks/station";
import InfoTip from "./InfoTip";
import Markdown from "./Markdown";

interface Props {
  projectId: number;
}

type DocKey = "spec" | "plan" | "tasks";
const DOCS: readonly DocKey[] = ["spec", "plan", "tasks"];

const docText = (s: SpecView, k: DocKey): string => (k === "spec" ? s.specMd : k === "plan" ? s.planMd : s.tasksMd);

/** Document à afficher par défaut : celui de l'étape en cours (le dernier écrit après le code). */
const defaultDoc = (stage: SpecStage): DocKey => (stage === "spec" || stage === "plan" ? stage : "tasks");

/** Panneau « Spec » : étapes, document Markdown et décisions de l'utilisateur. */
function SpecPanel({ projectId }: Props) {
  const { t } = useTranslation();
  const toast = useToast();
  const [open, setOpen] = useState<boolean>(true);
  const [busy, setBusy] = useState<boolean>(false);
  const [comment, setComment, clearComment] = useDraft(`spec:${projectId}`);
  const [asking, setAsking] = useState<boolean>(comment !== "");
  const [picked, setPicked] = useState<DocKey | null>(null);
  const spec = specRes.use(projectId).data ?? null;
  const specFirst = stationRes.use(projectId).data?.specFirst === true;

  useEffect(() => {
    const reload = () => void specRes.reload(projectId);
    const offs = ["spec-changed", "chat-changed", "taskgraph-changed"].map((ev) => listen(ev, reload));
    return () => offs.forEach((o) => void o.then((f) => f()));
  }, [projectId]);

  if (spec === null) {
    if (!specFirst) return null;
    return (
      <section className="usage spec spec-idle" aria-label={t("spec.title")} data-testid="spec-panel-idle">
        <p className="muted small">
          <FileText size={14} aria-hidden="true" /> {t("spec.idle")}
        </p>
      </section>
    );
  }

  const act = async (fn: () => Promise<void>, ok: string) => {
    setBusy(true);
    try {
      await fn();
      toast.success(ok);
      setAsking(false);
      clearComment();
      setPicked(null);
    } catch (e) {
      toast.error(errMsg(e));
    } finally {
      setBusy(false);
      await specRes.reload(projectId);
    }
  };

  const current = spec.stage === "done" ? -1 : SPEC_STEPS.indexOf(spec.stage);
  const pending = spec.state === "pending";
  const doc = picked ?? defaultDoc(spec.stage);
  const text = docText(spec, doc);
  const available = DOCS.filter((k) => docText(spec, k) !== "");

  return (
    <section className="usage spec" aria-label={t("spec.title")} data-testid="spec-panel">
      <div className="usage-head">
        <button
          type="button"
          className="usage-toggle"
          aria-expanded={open}
          aria-controls="spec-body"
          title={t("spec.toggle")}
          onClick={() => setOpen((o) => !o)}
        >
          {open ? <ChevronDown size={14} aria-hidden="true" /> : <ChevronRight size={14} aria-hidden="true" />}
          <FileText size={16} aria-hidden="true" />
          <h2 className="usage-title">{t("spec.title")}</h2>
        </button>
        <span className="spec-why muted small" data-testid="spec-why">
          {t("spec.why")}
          <InfoTip label={t("spec.why")}>{t("spec.whyBody")}</InfoTip>
        </span>
      </div>
      {open && (
        <div id="spec-body" className="usage-body">
          <p className="spec-name">
            <strong>{spec.title}</strong> <span className="mono muted small">{spec.dir}</span>
          </p>
          <ol className="spec-steps" aria-label={t("spec.steps")} data-testid="spec-steps">
            {SPEC_STEPS.map((s, i) => (
              <li
                key={s}
                className={`spec-step${i < current || spec.stage === "done" ? " spec-step--done" : ""}${i === current ? " spec-step--now" : ""}`}
                aria-current={i === current ? "step" : undefined}
                data-step={s}
              >
                <span className="spec-dot" aria-hidden="true">
                  {i < current || spec.stage === "done" ? <Check size={11} /> : i + 1}
                </span>
                {t(`spec.step.${s}`)}
              </li>
            ))}
          </ol>
          <p className="spec-state small" data-testid="spec-state">
            {spec.stage === "done" && t("spec.state.done")}
            {(spec.stage === "spec" || spec.stage === "plan" || spec.stage === "tasks") && (
              <>
                {spec.state === "drafting" && <Loader2 size={12} className="spin" aria-hidden="true" />}{" "}
                {t(spec.state === "drafting" ? "spec.state.drafting" : "spec.state.pending", {
                  doc: t(`spec.doc.${spec.stage}`),
                })}
              </>
            )}
            {spec.stage === "code" && t("spec.state.code", { done: spec.taskDone, total: spec.taskTotal })}
            {spec.stage === "review" && t("spec.state.review")}
            {spec.taskFailed > 0 && <span className="spec-failed"> · {t("spec.failed", { count: spec.taskFailed })}</span>}
          </p>
          {spec.state === "drafting" && spec.feedback !== "" && (
            <p className="muted small spec-feedback">{t("spec.yourComment", { text: spec.feedback })}</p>
          )}
          {spec.clarifications > 0 && (
            <p className="spec-warn small" data-testid="spec-clarify">
              {t("spec.clarifications", { count: spec.clarifications })}
            </p>
          )}
          {available.length > 1 && (
            <div className="seg" role="group" aria-label={t("spec.documents")}>
              {available.map((k) => (
                <button key={k} type="button" aria-pressed={doc === k} onClick={() => setPicked(k)}>
                  {k}.md
                </button>
              ))}
            </div>
          )}
          {text !== "" && (
            <div className="spec-doc" data-testid="spec-doc">
              <Markdown text={text} owner="local" repo="spec" />
            </div>
          )}
          {pending && (
            <div className="spec-actions" data-testid="spec-actions">
              <button
                type="button"
                className="btn btn--sm"
                disabled={busy}
                data-testid="spec-validate"
                onClick={() => void act(() => specValidate(spec.id), t("spec.validated"))}
              >
                <Check size={14} aria-hidden="true" /> {t("spec.validate")}
              </button>
              <button
                type="button"
                className="btn btn--soft btn--sm"
                disabled={busy}
                aria-expanded={asking}
                data-testid="spec-changes"
                onClick={() => setAsking((a) => !a)}
              >
                {t("spec.changes")}
              </button>
            </div>
          )}
          {pending && asking && (
            <form
              className="spec-form"
              onSubmit={(e) => {
                e.preventDefault();
                void act(() => specRequestChanges(spec.id, comment), t("spec.changesSent"));
              }}
            >
              <label className="field">
                <span>{t("spec.commentLabel")}</span>
                <textarea
                  rows={3}
                  value={comment}
                  disabled={busy}
                  placeholder={t("spec.commentPlaceholder")}
                  data-testid="spec-comment"
                  onChange={(e) => setComment(e.target.value)}
                />
              </label>
              <button
                type="submit"
                className="btn btn--sm"
                disabled={busy || comment.trim() === ""}
                data-testid="spec-send"
              >
                {t("spec.send")}
              </button>
            </form>
          )}
          {spec.stage !== "done" && (
            <div className="spec-actions">
              <button
                type="button"
                className="btn btn--soft btn--sm"
                disabled={busy}
                title={spec.stage === "review" ? t("spec.closeDoneHint") : t("spec.closeHint")}
                data-testid="spec-close"
                onClick={() => void act(() => specClose(spec.id), t("spec.closed"))}
              >
                {spec.stage === "review" ? t("spec.closeDone") : t("spec.close")}
              </button>
            </div>
          )}
        </div>
      )}
    </section>
  );
}

export default SpecPanel;
