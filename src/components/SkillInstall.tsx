import { useEffect, useRef, useState } from "react";
import { ask } from "@tauri-apps/plugin-dialog";
import { useTranslation } from "react-i18next";
import { Download, ShieldAlert, X } from "lucide-react";
import { fmtBytes, libErrorText } from "./libErrorText";
import { useToast } from "../hooks/useToast";
import { projectsRes } from "../hooks/data";
import {
  activateSkill,
  inspectRepo,
  installSkills,
  onInstallProgress,
  type InspectResult,
  type InstallProgress,
  type InstallResult,
  type InstallTarget,
  type Scope,
  type SkillRef,
  trySkillIn,
} from "../hooks/skills";

type Phase =
  | { kind: "loading" }
  | { kind: "choose"; info: InspectResult }
  | { kind: "installing" }
  | { kind: "done"; results: InstallResult[]; activated: string }
  | { kind: "error"; message: string };

const isBig = (info: InspectResult, picked: SkillRef[]): boolean =>
  picked.reduce((n, s) => n + s.files, 0) > info.bigFiles || picked.reduce((n, s) => n + s.bytes, 0) > info.bigBytes;

/**
 * Parcours d'installation en une zone : lecture du dépôt, choix des skills (si
 * plusieurs), confirmation d'un gros skill, progression, puis choix d'activation.
 * Rien n'est activé (ni écrit dans `~/.claude`) avant un clic sur l'un des choix.
 */
export default function SkillInstall({
  target,
  currentProjectId,
  onClose,
}: {
  target: InstallTarget;
  currentProjectId: number | null;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const toast = useToast();
  const projects = projectsRes.use("all").data ?? [];
  const [phase, setPhase] = useState<Phase>({ kind: "loading" });
  const [picked, setPicked] = useState<string[]>([]);
  const [progress, setProgress] = useState<InstallProgress | null>(null);
  const [busy, setBusy] = useState<boolean>(false);
  const started = useRef<boolean>(false);

  const run = async (info: InspectResult, dirs: string[]) => {
    setPhase({ kind: "installing" });
    setProgress(null);
    const stop = await onInstallProgress((p) => {
      if (p.owner === target.owner && p.repo === target.repo) setProgress(p);
    });
    try {
      const results = await installSkills(target, dirs);
      const names = results.map((r) => r.skill.name).join(", ");
      toast.success(t("skillsLib.installedOk", { name: names }));
      setPhase({ kind: "done", results, activated: "" });
    } catch (e) {
      setPhase({ kind: "error", message: `${t("skillsLib.installFailed")} : ${libErrorText(t, e)}` });
      void info;
    } finally {
      stop();
    }
  };

  useEffect(() => {
    if (started.current) return;
    started.current = true;
    inspectRepo(target)
      .then((info) => {
        if (info.skills.length === 0) {
          setPhase({ kind: "error", message: t("skillsLib.noSkillsFound") });
          return;
        }
        const first = info.skills[0];
        if (info.skills.length === 1 && first !== undefined && !isBig(info, [first])) {
          void run(info, [first.dir]);
          return;
        }
        // Un seul skill : coché, l'avertissement demande la confirmation. Plusieurs :
        // tout est coché sauf si la sélection serait volumineuse.
        const all = info.skills;
        setPicked(all.length === 1 || !isBig(info, all) ? all.map((s) => s.dir) : []);
        setPhase({ kind: "choose", info });
      })
      .catch((e: unknown) => setPhase({ kind: "error", message: libErrorText(t, e) }));
    // Lancé une seule fois à l'ouverture.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const activate = async (results: InstallResult[], scope: Scope, projectId: number | null, label: string) => {
    setBusy(true);
    try {
      for (const r of results) {
        const high = r.audit.risk === "high";
        if (high && !(await ask(t("skillsLib.confirmHigh", { name: r.skill.name }), { kind: "warning" }))) continue;
        await activateSkill({
          owner: r.skill.owner,
          repo: r.skill.repo,
          skill: r.skill.skill,
          scope,
          projectId,
          confirmHigh: high,
          agentsPointer: true,
        });
      }
      toast.success(t("skillsLib.activatedIn", { name: results.map((r) => r.skill.name).join(", "), where: label }));
      setPhase({ kind: "done", results, activated: label });
    } catch (e) {
      toast.error(libErrorText(t, e));
    } finally {
      setBusy(false);
    }
  };

  const title = `${target.owner}/${target.repo}${target.path === "" ? "" : `/${target.path}`}`;
  const close = (
    <button type="button" className="btn btn--ghost btn--sm" aria-label={t("skillsLib.close")} onClick={onClose}>
      <X size={14} aria-hidden="true" />
    </button>
  );

  return (
    <div className="skills-flow" data-testid="skills-flow" data-phase={phase.kind}>
      <div className="skills-flow-head">
        <strong className="mono">{title}</strong>
        {close}
      </div>
      {phase.kind === "loading" && <p className="muted small">{t("skillsLib.reading")}</p>}
      {phase.kind === "error" && (
        <p role="alert" className="alert" data-testid="skills-flow-error">
          {phase.message}
        </p>
      )}
      {phase.kind === "choose" && (
        <ChooseBlock
          info={phase.info}
          picked={picked}
          setPicked={setPicked}
          onInstall={() => void run(phase.info, picked)}
        />
      )}
      {phase.kind === "installing" && (
        <div data-testid="skills-progress" aria-live="polite">
          <progress
            max={progress?.total ?? undefined}
            value={progress?.total != null ? progress.bytes : undefined}
            aria-label={t("skillsLib.downloading")}
          />
          <p className="muted small">
            {progress === null
              ? t("skillsLib.downloading")
              : t("skillsLib.progress", { size: fmtBytes(progress.bytes), files: progress.files })}
          </p>
        </div>
      )}
      {phase.kind === "done" && (
        <div data-testid="skills-activation">
          <p className="small">
            <strong>{t("skillsLib.installedDone", { count: phase.results.length, name: phase.results.map((r) => r.skill.name).join(", ") })}</strong>
          </p>
          {phase.results.some((r) => r.audit.risk === "high") && (
            <p className="alert alert--warn small" role="alert">
              <ShieldAlert size={14} aria-hidden="true" /> {t("skillsLib.auditHigh")}
            </p>
          )}
          {phase.activated === "" ? (
            <ActivationChoice
              results={phase.results}
              projects={projects}
              currentProjectId={currentProjectId}
              busy={busy}
              onChoose={activate}
              onLater={onClose}
            />
          ) : (
            <p className="muted small" data-testid="skills-activated">
              {t("skillsLib.activatedWhere", { where: phase.activated })}
            </p>
          )}
        </div>
      )}
    </div>
  );
}

function ChooseBlock({
  info,
  picked,
  setPicked,
  onInstall,
}: {
  info: InspectResult;
  picked: string[];
  setPicked: (v: string[]) => void;
  onInstall: () => void;
}) {
  const { t } = useTranslation();
  const chosen = info.skills.filter((s) => picked.includes(s.dir));
  const big = isBig(info, chosen);
  const files = chosen.reduce((n, s) => n + s.files, 0);
  const bytes = chosen.reduce((n, s) => n + s.bytes, 0);
  return (
    <div data-testid="skills-choose">
      {info.skills.length > 1 && <p className="small">{t("skillsLib.chooseSkills")}</p>}
      <ul className="skills-choose-list">
        {info.skills.map((s) => (
          <li key={s.dir}>
            <label className="bench-check">
              <input
                type="checkbox"
                checked={picked.includes(s.dir)}
                data-testid={`skills-pick-${s.folder}`}
                onChange={(e) => setPicked(e.target.checked ? [...picked, s.dir] : picked.filter((d) => d !== s.dir))}
              />
              <span className="mono">{s.folder}</span>
              <span className="muted small">
                {t("skillsLib.sizeFiles", { size: fmtBytes(s.bytes), files: s.files.toLocaleString() })}
              </span>
            </label>
          </li>
        ))}
      </ul>
      {big && (
        <p className="alert alert--warn small" role="alert" data-testid="skills-big-confirm">
          <ShieldAlert size={14} aria-hidden="true" />{" "}
          {t("skillsLib.bigWarn", { size: fmtBytes(bytes), files: files.toLocaleString() })}
        </p>
      )}
      <button
        type="button"
        className="btn btn--primary btn--sm"
        disabled={chosen.length === 0}
        data-testid="skills-flow-install"
        onClick={onInstall}
      >
        <Download size={14} aria-hidden="true" /> {big ? t("skillsLib.installAnyway") : t("skillsLib.installSelected", { count: chosen.length })}
      </button>
    </div>
  );
}

/**
 * « Activer : pour tous mes projets · pour <projet courant> · plus tard ».
 * Défaut comme pour les packs : le projet courant, sinon le premier projet,
 * sinon tous les projets.
 */
function ActivationChoice({
  results,
  projects,
  currentProjectId,
  busy,
  onChoose,
  onLater,
}: {
  results: InstallResult[];
  projects: { id: number; name: string }[];
  currentProjectId: number | null;
  busy: boolean;
  onChoose: (results: InstallResult[], scope: Scope, projectId: number | null, label: string) => Promise<void>;
  onLater: () => void;
}) {
  const { t } = useTranslation();
  const project = projects.find((p) => p.id === currentProjectId) ?? projects[0] ?? null;
  const globalLabel = t("skillsLib.forAll");
  return (
    <div className="skills-activation" role="group" aria-label={t("skillsLib.activateLabel")}>
      <span className="small">{t("skillsLib.activateLabel")}</span>
      {project !== null && (
        <button
          type="button"
          className="btn btn--primary btn--sm"
          disabled={busy}
          data-testid="skills-activate-project"
          onClick={() => void onChoose(results, "project", project.id, project.name)}
        >
          {t("skillsLib.forProject", { name: project.name })}
        </button>
      )}
      <button
        type="button"
        className={`btn btn--sm ${project === null ? "btn--primary" : "btn--soft"}`}
        disabled={busy}
        data-testid="skills-activate-global"
        onClick={() => void onChoose(results, "global", null, globalLabel)}
      >
        {globalLabel}
      </button>
      {project !== null && results.length === 1 && results[0] !== undefined && (
        <button
          type="button"
          className="btn btn--soft btn--sm"
          disabled={busy}
          data-testid="skills-try-inline"
          title={t("skillsLib.try.hint")}
          onClick={() => {
            const r = results[0];
            if (r === undefined) return;
            trySkillIn(project.id, { owner: r.skill.owner, repo: r.skill.repo, skill: r.skill.skill, name: r.skill.name });
            onLater();
          }}
        >
          {t("skillsLib.try.button")}
        </button>
      )}
      <button type="button" className="btn btn--ghost btn--sm" disabled={busy} data-testid="skills-activate-later" onClick={onLater}>
        {t("skillsLib.later")}
      </button>
    </div>
  );
}
