import { useEffect, useRef, useState } from "react";
import { ask } from "@tauri-apps/plugin-dialog";
import { useTranslation } from "react-i18next";
import { Plus } from "lucide-react";
import SkillInstall from "./SkillInstall";
import { libErrorText } from "./libErrorText";
import { useToast } from "../hooks/useToast";
import {
  installedRes,
  libError,
  parseTarget,
  projectSkillsRes,
  setProjectSkill,
  type InstallTarget,
  type ProjectLibSkill,
  type SkillMode,
} from "../hooks/skills";

const MODES: readonly SkillMode[] = ["off", "project", "profiles"];
const isMode = (v: string): v is SkillMode => MODES.some((m) => m === v);
const idOf = (s: ProjectLibSkill): string => `${s.owner}/${s.repo}/${s.skill}`;

/** Onglet Skills d'un projet : ce qui agit déjà, et le réglage de la bibliothèque. */
export default function ProjectSkillsPanel({ projectId }: { projectId: number }) {
  const { t } = useTranslation();
  const toast = useToast();
  const view = projectSkillsRes.use(projectId);
  const installed = installedRes.use("all").data;
  const [draft, setDraft] = useState<Record<string, number[]>>({});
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

  const apply = async (s: ProjectLibSkill, mode: SkillMode, profiles: number[]) => {
    const args = { projectId, owner: s.owner, repo: s.repo, skill: s.skill, mode, profiles };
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

  const onMode = (s: ProjectLibSkill, value: string) => {
    if (!isMode(value)) return;
    const k = idOf(s);
    if (value === "profiles") {
      setDraft((d) => ({ ...d, [k]: s.profiles }));
      return;
    }
    setDraft((d) => Object.fromEntries(Object.entries(d).filter(([key]) => key !== k)));
    void apply(s, value, []);
  };

  const toggle = (s: ProjectLibSkill, id: number) => {
    const cur = draft[idOf(s)] ?? s.profiles;
    const next = cur.includes(id) ? cur.filter((x) => x !== id) : [...cur, id];
    setDraft((d) => ({ ...d, [idOf(s)]: next }));
    if (next.length > 0) void apply(s, "profiles", next);
    else void apply(s, "off", []);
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

  const data = view.data;
  return (
    <section className="proj-skills" data-testid="project-skills">
      <h3>{t("projectSkills.active")}</h3>
      {data === undefined ? null : data.active.length === 0 ? (
        <p className="muted small">{t("projectSkills.activeEmpty")}</p>
      ) : (
        <ul className="proj-skills-list">
          {data.active.map((a, i) => (
            <li key={`${a.source}-${a.name}-${i}`} className="proj-skill">
              <strong>{a.name}</strong>
              <span className="tag tag--muted">
                {t(`projectSkills.source.${a.source}`, { names: a.profiles.join(", ") })}
              </span>
              {a.description !== "" && <span className="muted small proj-skill-desc">{a.description}</span>}
            </li>
          ))}
        </ul>
      )}

      <div className="proj-skills-head">
        <h3>{t("projectSkills.library")}</h3>
        <button type="button" className="btn btn--ghost btn--sm" onClick={() => setAdding((v) => !v)}>
          <Plus size={14} aria-hidden="true" /> {t("projectSkills.add")}
        </button>
      </div>
      <p className="muted small">{t("projectSkills.delivery")}</p>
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
      <ul className="proj-skills-list">
        {(data?.library ?? []).map((s) => {
          const k = idOf(s);
          const picked = draft[k];
          const value: SkillMode = picked !== undefined ? "profiles" : s.mode;
          return (
            <li key={k} className="proj-skill proj-skill--lib">
              <strong>{s.name}</strong>
              <select
                className="proj-skill-mode"
                value={value}
                aria-label={t("projectSkills.mode.label", { name: s.name })}
                onChange={(e) => onMode(s, e.target.value)}
              >
                {MODES.map((m) => (
                  <option key={m} value={m}>
                    {t(`projectSkills.mode.${m}`)}
                  </option>
                ))}
              </select>
              {s.agents > 0 && (
                <span className="muted small" title={t("projectSkills.agentsTitle")}>
                  {t("projectSkills.agents", { count: s.agents })}
                </span>
              )}
              {value === "profiles" && (
                <div
                  className="proj-skill-chips"
                  role="group"
                  aria-label={t("projectSkills.profilesLabel", { name: s.name })}
                >
                  {(data?.profiles ?? []).map((p) => (
                    <label key={p.id} className="proj-skill-chip">
                      <input
                        type="checkbox"
                        checked={(picked ?? s.profiles).includes(p.id)}
                        onChange={() => toggle(s, p.id)}
                      />
                      {p.name}
                    </label>
                  ))}
                  {(picked ?? s.profiles).length === 0 && (
                    <span className="muted small">{t("projectSkills.pickProfiles")}</span>
                  )}
                </div>
              )}
            </li>
          );
        })}
      </ul>
    </section>
  );
}
