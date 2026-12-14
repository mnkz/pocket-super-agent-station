import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { Bot, CheckCircle2, GitMerge, ListChecks, Loader2, FlaskConical, Search, XCircle, type LucideIcon } from "lucide-react";
import { formatUsd } from "../format";
import { agentsRes } from "../hooks/data";
import { useShares, type Share } from "../hooks/share";
import { errMsg } from "../hooks/resource";
import CostShare from "./CostShare";
import { recipeRunRes, recipesRes, useRecipeRun, useRecipes, type RecipeStep, type StepKind } from "../hooks/recipes";
import { useSessions } from "../hooks/useSessions";
import { useToast } from "../hooks/useToast";

const KIND_ICON: Record<StepKind, LucideIcon> = {
  agent: Bot,
  check: ListChecks,
  review: Search,
  test: FlaskConical,
  merge: GitMerge,
};

interface Props {
  projectId: number;
  /** Vue large (onglet Missions) : sortie dépliable par étape. */
  wide?: boolean;
  onOpenTerminal: (sessionId: number) => void;
}

function StepRow({ step, wide, proposed, share, onOpen, onRetry }: {
  step: RecipeStep;
  wide: boolean;
  proposed: boolean;
  share: Share | null | undefined;
  onOpen: (agentId: number) => void;
  onRetry: (stepId: number) => void;
}) {
  const { t } = useTranslation();
  const [open, setOpen] = useState<boolean>(false);
  const Icon = KIND_ICON[step.kind];
  const meta = [step.profile, step.tier].filter((x): x is string => x !== null && x !== "").join(" · ");
  const tries = step.retries > 0 && !proposed && step.attempts > 0 ? `${step.attempts}/${step.retries + 1}` : "";
  return (
    <li className={`recipe-step recipe-step--${step.status}`} data-testid={`recipe-step-${step.extId}`}>
      <div className="recipe-step-row">
        <span className="recipe-kind" title={t(`recipes.kind.${step.kind}`)}>
          <Icon size={13} aria-hidden="true" />
        </span>
        {step.agentId !== null ? (
          <button type="button" className="recipe-step-title link-btn" onClick={() => onOpen(step.agentId ?? 0)}>
            {step.title}
          </button>
        ) : (
          <span className="recipe-step-title">{step.title}</span>
        )}
        {meta !== "" && <span className="recipe-step-meta">{meta}</span>}
        {!proposed && (
          <span className="recipe-step-status">
            {step.status === "running" && <Loader2 size={12} className="spin" aria-hidden="true" />}
            {step.status === "done" && <CheckCircle2 size={12} aria-hidden="true" />}
            {step.status === "failed" && <XCircle size={12} aria-hidden="true" />}
            {t(`recipes.step.${step.status}`)}
            {tries !== "" && <span className="mono"> {tries}</span>}
            {step.costUsd > 0 && (
              <>
                {" "}
                <CostShare usd={step.costUsd} share={share} />
              </>
            )}
          </span>
        )}
        {step.status === "failed" && (
          <button type="button" className="btn btn--soft btn--sm" onClick={() => onRetry(step.id)}>
            {t("recipes.retry")}
          </button>
        )}
        {wide && step.lastOutput !== "" && (
          <button type="button" className="btn btn--soft btn--sm" aria-expanded={open} onClick={() => setOpen(!open)}>
            {t("recipes.output")}
          </button>
        )}
      </div>
      {step.check !== null && step.check !== "" && <code className="recipe-check mono">{step.check}</code>}
      {wide && open && <pre className="recipe-output mono">{step.lastOutput}</pre>}
    </li>
  );
}

/** Recette du projet : proposition à valider, puis suivi compact. Rien si aucun run. */
function RecipeCard({ projectId, wide = false, onOpenTerminal }: Props) {
  const { t, i18n } = useTranslation();
  const toast = useToast();
  const view = useRecipeRun(projectId);
  const sessions = useSessions();
  const [budget, setBudget] = useState<string>("");
  const [busy, setBusy] = useState<boolean>(false);
  const [name, setName] = useState<string | null>(null);
  const lng = i18n.language;
  const agents = agentsRes.use(projectId).data;
  const cliOf = (agentId: number | null): string | null =>
    agentId === null ? null : (agents?.find((a) => a.id === agentId)?.cliId ?? null);
  // Part du quota : par étape (CLI de son agent) et pour le total (CLI de l'orchestrateur).
  const runCli = cliOf(view?.run.ownerAgentId ?? null) ?? cliOf(view?.steps.find((s) => s.agentId !== null)?.agentId ?? null);
  const shares = useShares(
    view === null
      ? []
      : [
          ...(view.run.spentUsd > 0 ? [{ key: "run", cliId: runCli, projectId, usd: view.run.spentUsd }] : []),
          ...view.steps
            .filter((s) => s.costUsd > 0)
            .map((s) => ({ key: `s${s.id}`, cliId: cliOf(s.agentId) ?? runCli, projectId, usd: s.costUsd })),
        ],
  );

  if (view === null) return null;
  const { run, steps } = view;
  if (run.status === "cancelled" && !wide) return null;

  const act = async (cmd: string, args: Record<string, unknown>, after?: () => void) => {
    setBusy(true);
    try {
      await invoke(cmd, args);
      after?.();
    } catch (e) {
      toast.error(errMsg(e));
    } finally {
      setBusy(false);
      void recipeRunRes.reload(projectId);
    }
  };

  const openAgent = (agentId: number) => {
    const own = sessions.filter((x) => x.agentId === agentId);
    const running = own.filter((x) => x.status === "running");
    const sid = (running[running.length - 1] ?? own[own.length - 1])?.sessionId;
    if (sid !== undefined) onOpenTerminal(sid);
  };

  const parsedBudget = (): number | undefined => {
    const n = Number(budget.replace(",", "."));
    return budget.trim() !== "" && Number.isFinite(n) && n > 0 ? n : undefined;
  };

  const proposed = run.status === "proposed";
  const saveName = name ?? run.name;
  const cost = (n: number) => formatUsd(n, lng);

  return (
    <li className={`recipe-card${wide ? " recipe-card--wide" : ""}`} data-testid="recipe-card">
      <div className="recipe-head">
        <span className="recipe-title">
          {proposed ? t("recipes.proposed", { name: run.name }) : run.name}
        </span>
        <span className={`recipe-badge recipe-badge--${run.status}`}>{t(`recipes.status.${run.status}`)}</span>
      </div>
      <ul className="recipe-steps">
        {steps.map((s) => (
          <StepRow
            key={s.id}
            step={s}
            wide={wide}
            proposed={proposed}
            share={shares.get(`s${s.id}`)}
            onOpen={openAgent}
            onRetry={(id) => void act("recipe_retry_step", { taskId: id })}
          />
        ))}
      </ul>
      <div className="recipe-foot">
        {(run.budgetUsd !== null || run.spentUsd > 0) && (
          <span className="recipe-cost mono">
            {run.budgetUsd !== null ? (
              t("recipes.costOf", { spent: cost(run.spentUsd), budget: cost(run.budgetUsd) })
            ) : (
              <CostShare usd={run.spentUsd} share={shares.get("run")} />
            )}
          </span>
        )}
        {proposed && (
          <>
            <button type="button" className="btn btn--primary btn--sm" disabled={busy} onClick={() => void act("recipe_start", { runId: run.id })}>
              {t("recipes.start")}
            </button>
            <button type="button" className="btn btn--soft btn--sm" disabled={busy} onClick={() => void act("recipe_cancel", { runId: run.id })}>
              {t("recipes.cancel")}
            </button>
          </>
        )}
        {run.status === "running" && (
          <button type="button" className="btn btn--soft btn--sm" disabled={busy} onClick={() => void act("recipe_cancel", { runId: run.id })}>
            {t("recipes.stop")}
          </button>
        )}
        {run.status === "paused" && (
          <>
            <input
              className="input recipe-budget"
              inputMode="decimal"
              value={budget}
              placeholder={t("recipes.budgetPlaceholder")}
              aria-label={t("recipes.budget")}
              onChange={(e) => setBudget(e.target.value)}
            />
            <button
              type="button"
              className="btn btn--primary btn--sm"
              disabled={busy}
              onClick={() => void act("recipe_start", { runId: run.id, budgetUsd: parsedBudget() })}
            >
              {t("recipes.resume")}
            </button>
          </>
        )}
        {run.status === "done" && (
          <>
            <input
              className="input recipe-name"
              value={saveName}
              aria-label={t("recipes.saveName")}
              onChange={(e) => setName(e.target.value)}
            />
            <button
              type="button"
              className="btn btn--soft btn--sm"
              disabled={busy || saveName.trim() === ""}
              onClick={() =>
                void act("recipe_save", { runId: run.id, name: saveName.trim() }, () => {
                  void recipesRes.reload("all");
                  toast.success(t("recipes.savedToast"));
                })
              }
            >
              {t("recipes.save")}
            </button>
          </>
        )}
      </div>
    </li>
  );
}

/** Recettes enregistrées : nom, nombre d'étapes, suppression. */
export function SavedRecipes() {
  const { t } = useTranslation();
  const toast = useToast();
  const list = useRecipes();
  const remove = async (id: number) => {
    try {
      await invoke("recipe_delete", { id });
    } catch (e) {
      toast.error(errMsg(e));
    }
    void recipesRes.reload("all");
  };
  return (
    <section className="recipes-saved" aria-label={t("recipes.saved.title")}>
      <h3 className="recipes-h">{t("recipes.saved.title")}</h3>
      {list.length === 0 ? (
        <p className="recipes-empty">{t("recipes.saved.empty")}</p>
      ) : (
        <ul className="recipes-list">
          {list.map((r) => (
            <li key={r.id} className="recipes-item">
              <span className="recipes-item-name">{r.name}</span>
              <span className="recipes-item-meta">{t("recipes.saved.steps", { count: r.steps.length })}</span>
              <button type="button" className="btn btn--soft btn--sm" onClick={() => void remove(r.id)}>
                {t("recipes.saved.delete")}
              </button>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}

export default RecipeCard;
