import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { Loader2, RotateCcw, TriangleAlert } from "lucide-react";
import { agentsRes, type Agent } from "../hooks/data";
import { errMsg } from "../hooks/resource";
import { useToast } from "../hooks/useToast";

interface ResumeOutcome {
  agentId: number;
  native: boolean;
}

interface ResumeReport {
  resumed: ResumeOutcome[];
  errors: string[];
}

export interface ResumeApi {
  interrupted: Agent[];
  busy: boolean;
  one: (a: Agent) => Promise<void>;
  all: () => Promise<void>;
}

/** Reprise des agents interrompus d'un projet (la logique est en Rust). */
export function useResume(projectId: number | null, agents: Agent[]): ResumeApi {
  const { t } = useTranslation();
  const toast = useToast();
  const [busy, setBusy] = useState<boolean>(false);
  const interrupted = agents.filter((a) => a.sessionState === "interrupted" && a.reviewState === null);

  const reload = () => {
    if (projectId !== null) void agentsRes.reload(projectId);
  };

  const one = async (a: Agent): Promise<void> => {
    setBusy(true);
    try {
      const o = await invoke<ResumeOutcome>("resume_agent_cmd", { agentId: a.id });
      toast.info(t(o.native ? "resume.resumedNative" : "resume.resumedFallback", { name: a.name }));
    } catch (e: unknown) {
      toast.error(`${t("resume.failed")} : ${errMsg(e)}`);
    } finally {
      setBusy(false);
      reload();
    }
  };

  const all = async (): Promise<void> => {
    setBusy(true);
    try {
      const r = await invoke<ResumeReport>("resume_all_cmd", { projectId });
      toast.info(t("resume.resumedCount", { count: r.resumed.length }));
      for (const e of r.errors) toast.error(`${t("resume.failed")} : ${e}`);
    } catch (e: unknown) {
      toast.error(`${t("resume.failed")} : ${errMsg(e)}`);
    } finally {
      setBusy(false);
      reload();
    }
  };

  return { interrupted, busy, one, all };
}

function ResumeBanner({ resume }: { resume: ResumeApi }) {
  const { t } = useTranslation();
  const n = resume.interrupted.length;
  if (n === 0) return null;
  return (
    <div className="resume-banner" role="status" data-testid="resume-banner">
      <TriangleAlert size={16} aria-hidden="true" />
      <div className="resume-text">
        <strong>{t("resume.banner", { count: n })}</strong>
        <span className="muted small">{t("resume.bannerHint")}</span>
      </div>
      <button
        type="button"
        className="btn btn--primary btn--sm"
        data-testid="resume-all"
        disabled={resume.busy}
        onClick={() => void resume.all()}
      >
        {resume.busy ? <Loader2 size={13} className="spin" aria-hidden="true" /> : <RotateCcw size={13} aria-hidden="true" />}{" "}
        {t("resume.all")}
      </button>
    </div>
  );
}

export default ResumeBanner;
