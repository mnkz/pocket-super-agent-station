import { useEffect, useRef, useState } from "react";
import { ask } from "@tauri-apps/plugin-dialog";
import { useTranslation } from "react-i18next";
import { Plus, TriangleAlert } from "lucide-react";
import SkillInstall from "./SkillInstall";
import ColumnCheck from "./ColumnCheck";
import { ctxProps, type MenuItem } from "./ContextMenu";
import { openDirAction } from "../hooks/ctxActions";
import { libErrorText } from "./libErrorText";
import { useToast } from "../hooks/useToast";
import {
  installedRes,
  libError,
  parseTarget,
  appliedTypeRes,
  applyType,
  clearType,
  removePersonalSkill,
  projectSkillsRes,
  projectTypesRes,
  setProjectSkill,
  setProjectSkillColumn,
  type InstallTarget,
  type ProjectLibSkill,
} from "../hooks/skills";

const idOf = (s: ProjectLibSkill): string => (s.source === "library" ? `${s.owner}/${s.repo}/${s.skill}` : `${s.source}:${s.dir}`);

/** Onglet Skills d'un projet : ce qui agit déjà, et le réglage de la bibliothèque. */
export default function ProjectSkillsPanel({ projectId }: { projectId: number }) {
  const { t, i18n } = useTranslation();
  const toast = useToast();
  const view = projectSkillsRes.use(projectId);
  const installed = installedRes.use("all").data;
  const lang = i18n.language.startsWith("fr") ? "fr" : "en";
  const typeId = appliedTypeRes.use(projectId).data?.typeId ?? null;
  const types = projectTypesRes.use(lang).data ?? [];
  const [dismissed, setDismissed] = useState<boolean>(false);
  const [adding, setAdding] = useState<boolean>(false);
  const [input, setInput] = useState<string>("");
  const [err, setErr] = useState<string>("");
  const [flow, setFlow] = useState<{ target: InstallTarget; n: number } | null>(null);
  const first = useRef<boolean>(true);

  // Une installation (ou une activation ailleurs) met la bibliothèque à jour.
  useEffect(() => {
    if (first.current) {
      first.current = false;
      return;
    }
    void projectSkillsRes.reload(projectId);
  }, [installed, projectId]);

  const apply = async (s: ProjectLibSkill, all: boolean, profiles: number[]) => {
    const args = { projectId, owner: s.owner, repo: s.repo, skill: s.skill, all, profiles };
    try {
      try {
        await setProjectSkill({ ...args, confirmHigh: false });
      } catch (e) {
        if (libError(e).code !== "HIGH_RISK") throw e;
        if (!(await ask(t("projectSkills.confirmHigh", { name: s.name }), { kind: "warning" }))) return;
        await setProjectSkill({ ...args, confirmHigh: true });
      }
    } catch (e) {
      toast.error(`${t("projectSkills.saveFailed")} : ${libErrorText(t, e)}`);
    }
  };

  const applyColumn = async (profileId: number | null, checked: boolean) => {
    const skills = (data?.library ?? []).filter((s) => s.source === "library");
    const args = {
      projectId,
      skills: skills.map((s) => ({ owner: s.owner, repo: s.repo, skill: s.skill })),
      profileId,
      checked,
    };
    setDismissed(true);
    try {
      try {
        await setProjectSkillColumn({ ...args, confirmHigh: false });
      } catch (e) {
        if (libError(e).code !== "HIGH_RISK") throw e;
        if (!(await ask(t("projectSkills.confirmHighColumn"), { kind: "warning" }))) return;
        await setProjectSkillColumn({ ...args, confirmHigh: true });
      }
    } catch (e) {
      toast.error(`${t("projectSkills.saveFailed")} : ${libErrorText(t, e)}`);
    }
  };

  const submit = () => {
    if (input.trim() === "") return;
    setErr("");
    parseTarget(input)
      .then((target) => setFlow((f) => ({ target, n: (f?.n ?? 0) + 1 })))
      .catch((e: unknown) => {
        setFlow(null);
        setErr(libErrorText(t, e));
      });
  };

  const changeType = async (id: string) => {
    try {
      if (id === "") {
        if (typeId === null || !(await ask(t("projectType.confirmClear"), { kind: "warning" }))) return;
        await clearType(projectId);
        return;
      }
      const picked = types.find((x) => x.id === id);
      if (picked === undefined) return;
      const files = ["AGENTS.md", "CLAUDE.md"];
      if (!(await ask(t("projectType.confirm", { files: files.join(", ") }), { kind: "warning" }))) return;
      await applyType(projectId, id, picked.instructions, files);
      toast.success(t("projectType.applied", { name: picked.name, count: files.length }));
    } catch (e) {
      toast.error(`${t("projectType.failed")} : ${libErrorText(t, e)}`);
    }
  };

  const menuOf = (s: ProjectLibSkill): MenuItem[] => {
    const items: MenuItem[] = [];
    if (s.dir !== "") items.push({ id: "open", label: t("ctx.openFolder"), onSelect: openDirAction(t, toast, s.dir) });
    if (s.removable) {
      items.push({
        id: "remove",
        label: t("projectSkills.removePersonal"),
        danger: true,
        onSelect: async () => {
          if (!(await ask(t("projectSkills.confirmRemove", { name: s.name }), { kind: "warning" }))) return;
          try {
            await removePersonalSkill(projectId, s.dir);
          } catch (e) {
            toast.error(`${t("projectSkills.removeFailed")} : ${libErrorText(t, e)}`);
          }
        },
      });
    }
    return items;
  };

  const data = view.data;
  // Nouveau projet : les skills recommandées pour son type sont pré-cochées dans « Tous » jusqu'à application.
  const proposal = data !== undefined && data.fresh && !dismissed && data.library.some((s) => s.recommended && s.source === "library");
  const editable = (data?.library ?? []).filter((s) => s.source === "library");
  const applyRecommended = async () => {
    setDismissed(true);
    for (const s of data?.library.filter((x) => x.recommended && x.source === "library") ?? []) await apply(s, true, s.profiles);
  };
  return (
    <section className="proj-skills" data-testid="project-skills">
      <div className="proj-skills-head">
        <h3>{t("projectSkills.title")}</h3>
        <button type="button" className="btn btn--ghost btn--sm" onClick={() => setAdding((v) => !v)}>
          <Plus size={14} aria-hidden="true" /> {t("projectSkills.add")}
        </button>
      </div>
      <label className="proj-skills-type small" data-testid="project-skills-type">
        {t("projectSkills.typeLabel")}{" "}
        <select value={typeId ?? ""} onChange={(e) => void changeType(e.target.value)}>
          <option value="">{t("projectSkills.typeNone")}</option>
          {types.map((x) => (
            <option key={x.id} value={x.id}>
              {x.name}
            </option>
          ))}
        </select>
      </label>
      <p className="muted small">{t("projectSkills.delivery")}</p>
      {proposal && (
        <p className="alert alert--warn small" data-testid="project-skills-proposal">
          {t("projectSkills.preChecked")}{" "}
          <button type="button" className="btn btn--soft btn--sm" onClick={() => void applyRecommended()}>
            {t("projectSkills.applyRecommended")}
          </button>
        </p>
      )}
      {adding && (
        <div className="proj-skills-add">
          <input
            type="text"
            value={input}
            placeholder={t("projectSkills.addPlaceholder")}
            aria-label={t("projectSkills.add")}
            onChange={(e) => setInput(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") submit();
            }}
          />
          <button type="button" className="btn btn--sm" onClick={submit}>
            {t("projectSkills.addGo")}
          </button>
        </div>
      )}
      {err !== "" && (
        <p role="alert" className="alert">
          {err}
        </p>
      )}
      {flow !== null && (
        <SkillInstall key={flow.n} target={flow.target} currentProjectId={projectId} onClose={() => setFlow(null)} />
      )}
      {data !== undefined && data.library.length === 0 && (
        <p className="muted small">{t("projectSkills.libraryEmpty")}</p>
      )}
      {data !== undefined && data.library.length > 0 && (
        <table className="proj-skills-grid" aria-label={t("projectSkills.grid.label")} data-testid="project-skills-grid">
          <thead>
            <tr>
              <th scope="col">{t("projectSkills.grid.skill")}</th>
              <th scope="col" title={t("projectSkills.grid.allHint")}>
                {t("projectSkills.grid.all")}{" "}
                <ColumnCheck
                  checked={editable.filter((s) => s.all || (proposal && s.recommended)).length}
                  total={editable.length}
                  label={t("projectSkills.grid.column", { who: t("projectSkills.grid.all") })}
                  onToggle={(next) => void applyColumn(null, next)}
                />
              </th>
              {data.profiles.map((p) => (
                <th key={p.id} scope="col">
                  {p.name}{" "}
                  <ColumnCheck
                    checked={editable.filter((s) => s.profiles.includes(p.id)).length}
                    total={editable.length}
                    label={t("projectSkills.grid.column", { who: p.name })}
                    onToggle={(next) => void applyColumn(p.id, next)}
                  />{" "}
                  {(p.skillsCut || p.cliUnsupported) && (
                    <TriangleAlert
                      size={12}
                      className="proj-skill-warn"
                      aria-label={p.skillsCut ? t("projectSkills.warn.colCut") : t("projectSkills.warn.colCli")}
                    />
                  )}
                </th>
              ))}
            </tr>
          </thead>
          <tbody>
            {data.library.map((s) => {
              const fixed = s.source !== "library";
              const preset = proposal && s.recommended && !fixed;
              const all = s.all || preset;
              const cut = data.profiles.filter((p) => s.blocked.includes(p.id) && p.skillsCut).map((p) => p.name);
              const cli = data.profiles.filter((p) => s.blocked.includes(p.id) && p.cliUnsupported).map((p) => p.name);
              return (
                <tr key={idOf(s)} className="proj-skill--lib" tabIndex={0} data-testid={`project-skill-${s.name}`} {...ctxProps(() => menuOf(s))}>
                  <th scope="row">
                    <strong>{s.name}</strong>
                    {fixed && (
                      <span
                        className="tag tag--muted"
                        title={s.source === "global" ? t("projectSkills.sourceHint.global") : t("projectSkills.sourceHint.repo")}
                      >
                        {s.source === "global" ? t("projectSkills.source.global") : t("projectSkills.source.repo")}
                      </span>
                    )}
                    {s.recommended && !fixed && <span className="tag tag--muted">{t("projectSkills.recommended")}</span>}
                    <span className="muted small proj-skill-roles">
                      {t("projectSkills.delivered", { n: preset ? data.profiles.length : s.roles, m: data.profiles.length })}
                      {s.agents > 0 && (
                        <span title={t("projectSkills.agentsTitle")}> · {t("projectSkills.agents", { count: s.agents })}</span>
                      )}
                    </span>
                    {cut.length > 0 && (
                      <span className="small proj-skill-warning" role="note">
                        <TriangleAlert size={12} aria-hidden="true" /> {t("projectSkills.warn.cut", { names: cut.join(", ") })}
                      </span>
                    )}
                    {cli.length > 0 && (
                      <span className="small proj-skill-warning" role="note">
                        <TriangleAlert size={12} aria-hidden="true" /> {t("projectSkills.warn.cli", { names: cli.join(", ") })}
                      </span>
                    )}
                  </th>
                  <td>
                    <input
                      type="checkbox"
                      checked={all}
                      disabled={fixed}
                      aria-label={t("projectSkills.grid.cell", { name: s.name, who: t("projectSkills.grid.all") })}
                      onChange={() => {
                        setDismissed(true);
                        void apply(s, !all, s.profiles);
                      }}
                    />
                  </td>
                  {data.profiles.map((p) => (
                    <td key={p.id}>
                      <input
                        type="checkbox"
                        checked={fixed || s.profiles.includes(p.id)}
                        disabled={fixed}
                        aria-label={t("projectSkills.grid.cell", { name: s.name, who: p.name })}
                        onChange={() => {
                          setDismissed(true);
                          const next = s.profiles.includes(p.id) ? s.profiles.filter((x) => x !== p.id) : [...s.profiles, p.id];
                          void apply(s, all, next);
                        }}
                      />
                    </td>
                  ))}
                </tr>
              );
            })}
          </tbody>
        </table>
      )}
    </section>
  );
}
