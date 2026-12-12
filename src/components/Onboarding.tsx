import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { useTranslation } from "react-i18next";
import {
  ArrowRight,
  Check,
  CircleDashed,
  FolderPlus,
  Loader2,
  Play,
  RefreshCw,
  Rocket,
  SquareTerminal,
  X,
} from "lucide-react";
import {
  agentsRes,
  clisRes,
  launchable,
  projectsRes,
  settingsRes,
  updateSettings,
  type AuthState,
  type Project,
} from "../hooks/data";
import { startDemo } from "../hooks/demo";
import { errMsg } from "../hooks/resource";
import { useToast } from "../hooks/useToast";

interface Props {
  /** Parcours terminé ou passé : l'écran se ferme. */
  onClose: () => void;
  /** Ouvre un projet dans la vue principale. */
  onOpenProject: (project: Project) => void;
  /** Affiche le terminal d'une session. */
  onOpenTerminal: (sessionId: number) => void;
  /** La démo vient d'être créée : ouvre son projet. */
  onDemoStarted: (projectId: number) => void;
}

const STEPS = [1, 2, 3] as const;
type Step = (typeof STEPS)[number];

const AUTH_KEY: Record<AuthState, "connected" | "disconnected" | "unknown"> = {
  connected: "connected",
  disconnected: "disconnected",
  unknown: "unknown",
};

function Onboarding({ onClose, onOpenProject, onOpenTerminal, onDemoStarted }: Props) {
  const { t } = useTranslation();
  const toast = useToast();
  const clisState = clisRes.use("all");
  const clis = clisState.data;
  const projects = projectsRes.use("all").data ?? [];
  const settings = settingsRes.use("all").data;
  const [step, setStep] = useState<Step>(1);
  const [refreshing, setRefreshing] = useState<boolean>(false);
  const [adding, setAdding] = useState<boolean>(false);
  const [chosenId, setChosenId] = useState<number | null>(null);
  const [cliChoice, setCliChoice] = useState<string>("");
  const [task, setTask] = useState<string>(t("onboarding.exampleTask"));
  const [launching, setLaunching] = useState<boolean>(false);
  const [demoBusy, setDemoBusy] = useState<boolean>(false);

  const chosen = projects.find((p) => p.id === chosenId) ?? null;
  const options = (clis ?? []).filter(launchable);
  const cliId = options.some((c) => c.id === cliChoice)
    ? cliChoice
    : (options.find((c) => c.id === settings?.defaultCliId)?.id ?? options[0]?.id ?? "");

  const finish = async () => {
    try {
      await updateSettings({ onboardingDone: true });
    } catch (e) {
      toast.error(`${t("settings.saveFailed")} : ${errMsg(e)}`);
    }
    onClose();
  };

  const refresh = async () => {
    setRefreshing(true);
    await clisRes.reload("all");
    setRefreshing(false);
  };

  const addProject = async () => {
    if (adding) return;
    setAdding(true);
    try {
      const dir = await open({ directory: true, multiple: false, title: t("projects.pickTitle") });
      if (typeof dir !== "string") return;
      const p = await invoke<Project>("add_project", { path: dir });
      projectsRes.set("all", [...projects, p]);
      setChosenId(p.id);
    } catch (e) {
      toast.error(`${t("projects.addFailed")} : ${errMsg(e)}`);
    } finally {
      setAdding(false);
    }
  };

  const launch = async () => {
    if (chosen === null || cliId === "" || task.trim() === "" || launching) return;
    setLaunching(true);
    try {
      const r = await invoke<{ sessionId: number }>("onboarding_first_task", {
        projectId: chosen.id,
        cliId,
        task,
      });
      await updateSettings({ onboardingDone: true });
      await agentsRes.reload(chosen.id);
      onOpenProject(chosen);
      onOpenTerminal(r.sessionId);
      onClose();
    } catch (e) {
      toast.error(`${t("onboarding.launchFailed")} : ${errMsg(e)}`);
    } finally {
      setLaunching(false);
    }
  };

  const demo = async () => {
    setDemoBusy(true);
    try {
      const s = await startDemo();
      await projectsRes.reload("all");
      if (s.projectId !== null) onDemoStarted(s.projectId);
      onClose();
    } catch (e) {
      toast.error(`${t("demo.startFailed")} : ${errMsg(e)}`);
    } finally {
      setDemoBusy(false);
    }
  };

  const demoButton = (
    <button type="button" className="btn btn--soft" disabled={demoBusy} onClick={() => void demo()} data-testid="onboarding-demo">
      {demoBusy ? <Loader2 size={14} className="spin" aria-hidden="true" /> : <Play size={14} aria-hidden="true" />}{" "}
      {t("onboarding.tryDemo")}
    </button>
  );

  return (
    <section className="onboarding" aria-label={t("onboarding.title")} data-testid="onboarding">
      <header className="onboarding-head">
        <div>
          <h1 className="onboarding-title with-icon">
            <Rocket size={18} aria-hidden="true" /> {t("onboarding.title")}
          </h1>
          <p className="muted">{t("onboarding.subtitle")}</p>
        </div>
        <button type="button" className="btn btn--ghost" onClick={() => void finish()} data-testid="onboarding-skip">
          <X size={14} aria-hidden="true" /> {t("onboarding.skip")}
        </button>
      </header>

      <ol className="onboarding-steps" aria-label={t("onboarding.stepsLabel")}>
        {STEPS.map((n) => (
          <li
            key={n}
            className={`onboarding-step${step === n ? " is-current" : ""}${step > n ? " is-done" : ""}`}
            aria-current={step === n ? "step" : undefined}
          >
            <span className="onboarding-num">{step > n ? <Check size={12} aria-hidden="true" /> : n}</span>
            {t(`onboarding.step${n}.name`)}
          </li>
        ))}
      </ol>

      <div className="onboarding-body">
        {step === 1 && (
          <div data-testid="onboarding-step-1">
            <h2 className="onboarding-h">{t("onboarding.step1.title")}</h2>
            <p className="muted small">{t("onboarding.step1.hint")}</p>
            {clis === undefined && clisState.loading && (
              <div className="skeleton-list" role="status" aria-label={t("clis.loading")}>
                <span className="skeleton skeleton-row" />
                <span className="skeleton skeleton-row" />
              </div>
            )}
            <ul className="onboarding-clis">
              {(clis ?? []).map((c) => (
                <li key={c.id} className="onboarding-cli" data-testid={`onboarding-cli-${c.id}`}>
                  <SquareTerminal size={14} aria-hidden="true" />
                  <strong>{c.name}</strong>
                  <span className="mono small muted">{c.version ?? ""}</span>
                  <span className="onboarding-cli-state">
                    {!c.installed ? (
                      <span className="tag">{t("onboarding.step1.absent")}</span>
                    ) : (
                      <span className={`tag tag--${c.auth === "connected" ? "live" : "plain"}`}>
                        {t(`onboarding.step1.auth.${AUTH_KEY[c.auth]}`)}
                      </span>
                    )}
                  </span>
                </li>
              ))}
            </ul>
            {clis !== undefined && options.length === 0 && (
              <p className="onboarding-note" role="status">
                {t("onboarding.step1.none")}
              </p>
            )}
            <div className="onboarding-actions">
              <button type="button" className="btn btn--soft" disabled={refreshing} onClick={() => void refresh()}>
                <RefreshCw size={14} className={refreshing ? "spin" : undefined} aria-hidden="true" /> {t("onboarding.step1.refresh")}
              </button>
              {options.length === 0 && demoButton}
              <button type="button" className="btn btn--primary" onClick={() => setStep(2)} data-testid="onboarding-next">
                {t("onboarding.next")} <ArrowRight size={14} aria-hidden="true" />
              </button>
            </div>
          </div>
        )}

        {step === 2 && (
          <div data-testid="onboarding-step-2">
            <h2 className="onboarding-h">{t("onboarding.step2.title")}</h2>
            <p className="muted small">{t("onboarding.step2.hint")}</p>
            {projects.length > 0 && (
              <ul className="onboarding-projects" role="listbox" aria-label={t("projects.title")}>
                {projects.map((p) => (
                  <li key={p.id}>
                    <button
                      type="button"
                      role="option"
                      aria-selected={chosenId === p.id}
                      className={`onboarding-project${chosenId === p.id ? " is-chosen" : ""}`}
                      onClick={() => setChosenId(p.id)}
                    >
                      <strong>{p.name}</strong>
                      <span className="mono small muted">{p.path}</span>
                    </button>
                  </li>
                ))}
              </ul>
            )}
            <div className="onboarding-actions">
              <button type="button" className="btn btn--soft" disabled={adding} onClick={() => void addProject()} data-testid="onboarding-add-project">
                {adding ? <Loader2 size={14} className="spin" aria-hidden="true" /> : <FolderPlus size={14} aria-hidden="true" />}{" "}
                {t("onboarding.step2.pick")}
              </button>
              <button type="button" className="btn btn--ghost" onClick={() => setStep(1)}>
                {t("onboarding.back")}
              </button>
              <button
                type="button"
                className="btn btn--primary"
                disabled={chosen === null}
                onClick={() => setStep(3)}
                data-testid="onboarding-next"
              >
                {t("onboarding.next")} <ArrowRight size={14} aria-hidden="true" />
              </button>
            </div>
          </div>
        )}

        {step === 3 && (
          <div data-testid="onboarding-step-3">
            <h2 className="onboarding-h">{t("onboarding.step3.title")}</h2>
            <p className="muted small">{t("onboarding.step3.hint", { project: chosen?.name ?? "" })}</p>
            {options.length === 0 ? (
              <p className="onboarding-note" role="status">
                {t("onboarding.step1.none")}
              </p>
            ) : (
              <>
                <label className="field field--narrow">
                  <span>{t("onboarding.step3.cli")}</span>
                  <select value={cliId} onChange={(e) => setCliChoice(e.target.value)} data-testid="onboarding-cli-select">
                    {options.map((c) => (
                      <option key={c.id} value={c.id}>
                        {c.name}
                      </option>
                    ))}
                  </select>
                </label>
                <label className="field">
                  <span>{t("onboarding.step3.task")}</span>
                  <textarea
                    rows={4}
                    value={task}
                    onChange={(e) => setTask(e.target.value)}
                    data-testid="onboarding-task"
                  />
                </label>
                <p className="muted small">{t("onboarding.step3.quota")}</p>
              </>
            )}
            <div className="onboarding-actions">
              <button type="button" className="btn btn--ghost" onClick={() => setStep(2)}>
                {t("onboarding.back")}
              </button>
              {options.length === 0 && demoButton}
              <button
                type="button"
                className="btn btn--primary"
                disabled={launching || chosen === null || cliId === "" || task.trim() === ""}
                onClick={() => void launch()}
                data-testid="onboarding-launch"
              >
                {launching ? <Loader2 size={14} className="spin" aria-hidden="true" /> : <CircleDashed size={14} aria-hidden="true" />}{" "}
                {t("onboarding.step3.launch")}
              </button>
            </div>
          </div>
        )}
      </div>

      <footer className="onboarding-foot">
        <span className="muted small">{t("onboarding.demoLead")}</span>
        {options.length > 0 && demoButton}
      </footer>
    </section>
  );
}

export default Onboarding;
