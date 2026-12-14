import { useNullableDraft } from "../hooks/useDraft";
import { useState } from "react";
import { ask } from "@tauri-apps/plugin-dialog";
import { useTranslation } from "react-i18next";
import { ChevronDown, ChevronRight, Compass, Download, Eye, Library, Trash2 } from "lucide-react";
import { usePackInstaller } from "./SkillPacks";
import { DiffBlock } from "./RulesPanel";
import { RULE_FILES, type FileDiff, type RuleFile } from "../hooks/rules";
import { errMsg } from "../hooks/resource";
import { useToast } from "../hooks/useToast";
import {
  appliedTypeRes,
  applyType,
  clearType,
  openSkillsView,
  packsRes,
  previewType,
  projectTypesRes,
} from "../hooks/skills";

/** Estimation grossière : caractères / 4 (même règle que le backend). */
const estimateTokens = (text: string): number => Math.ceil([...text].length / 4);

/** Type de projet : modèle, aperçu du bloc `psas:type` dans AGENTS.md / CLAUDE.md, application. */
function ProjectTypePanel({ projectId }: { projectId: number }) {
  const { t, i18n } = useTranslation();
  const toast = useToast();
  const lang = i18n.language.startsWith("fr") ? "fr" : "en";
  const types = projectTypesRes.use(lang).data ?? [];
  const applied = appliedTypeRes.use(projectId).data ?? null;
  const [open, setOpen] = useState<boolean>(false);
  const [typeId, setTypeId] = useState<string | null>(null);
  const [draft, setDraft] = useNullableDraft(`ptype:${projectId}`);
  const [files, setFiles] = useState<RuleFile[]>(["AGENTS.md", "CLAUDE.md"]);
  const [preview, setPreview] = useState<FileDiff[] | null>(null);
  const [busy, setBusy] = useState<boolean>(false);
  const installer = usePackInstaller();
  const combos = packsRes.use(lang).data;

  const currentId = typeId ?? applied?.typeId ?? null;
  const current = types.find((x) => x.id === currentId) ?? null;
  const appliedInfo = types.find((x) => x.id === applied?.typeId) ?? null;
  const text = draft ?? current?.instructions ?? "";
  const combo = combos?.combos.find((c) => c.id === current?.combo) ?? null;

  const pick = (id: string) => {
    setTypeId(id);
    setDraft(null);
    setPreview(null);
  };

  const showPreview = async () => {
    if (current === null) return;
    setBusy(true);
    try {
      setPreview(await previewType(projectId, current.id, text, files));
    } catch (e) {
      toast.error(`${t("projectType.failed")} : ${errMsg(e)}`);
    } finally {
      setBusy(false);
    }
  };

  const apply = async () => {
    if (current === null || preview === null) return;
    const todo = preview.filter((d) => d.changed);
    if (
      todo.length > 0 &&
      !(await ask(t("projectType.confirm", { files: todo.map((d) => d.file).join(", ") }), { kind: "warning" }))
    ) {
      return;
    }
    setBusy(true);
    try {
      const done = await applyType(projectId, current.id, text, files);
      toast.success(t("projectType.applied", { name: current.name, count: done.length }));
      setPreview(null);
      setTypeId(null);
      setDraft(null);
    } catch (e) {
      toast.error(`${t("projectType.failed")} : ${errMsg(e)}`);
    } finally {
      setBusy(false);
    }
  };

  const remove = async () => {
    if (!(await ask(t("projectType.confirmClear"), { kind: "warning" }))) return;
    setBusy(true);
    try {
      await clearType(projectId);
      toast.success(t("projectType.cleared"));
      setPreview(null);
    } catch (e) {
      toast.error(`${t("projectType.failed")} : ${errMsg(e)}`);
    } finally {
      setBusy(false);
    }
  };

  return (
    <section className="usage ptype" aria-label={t("projectType.title")} data-testid="ptype-panel">
      <div className="usage-head">
        <button
          type="button"
          className="usage-toggle"
          aria-expanded={open}
          aria-controls="ptype-body"
          title={t("projectType.toggle")}
          onClick={() => setOpen((o) => !o)}
        >
          {open ? <ChevronDown size={14} aria-hidden="true" /> : <ChevronRight size={14} aria-hidden="true" />}
          <Compass size={16} aria-hidden="true" />
          <h2 className="usage-title">{t("projectType.title")}</h2>
          {appliedInfo !== null && (
            <span className="tag tag--live" data-testid="ptype-current">
              {appliedInfo.name}
            </span>
          )}
        </button>
      </div>
      {open && (
        <div id="ptype-body" className="usage-body">
          <p className="muted small">{t("projectType.intro")}</p>
          <div className="ptype-list" role="radiogroup" aria-label={t("projectType.title")}>
            {types.map((x) => (
              <button
                key={x.id}
                type="button"
                role="radio"
                aria-checked={x.id === currentId}
                className="ptype-card"
                data-testid={`ptype-${x.id}`}
                onClick={() => pick(x.id)}
              >
                <strong>{x.name}</strong>
                {x.id === applied?.typeId && <span className="tag tag--live">{t("projectType.appliedTag")}</span>}
              </button>
            ))}
          </div>
          {current === null ? (
            <p className="muted small">{applied === null ? t("projectType.none") : ""}</p>
          ) : (
            <div className="ptype-detail" data-testid="ptype-detail">
              <p className="small">{current.description}</p>

              <h3 className="usage-h">{t("projectType.skills")}</h3>
              <p className="muted small">{t("projectType.skillsHint")}</p>
              <div className="ptype-chips">
                {current.skills.map((s) => (
                  <button
                    key={s.query}
                    type="button"
                    className="btn btn--ghost btn--sm"
                    data-testid={`ptype-skill-${s.query}`}
                    onClick={() => openSkillsView(s.query)}
                  >
                    <Library size={14} aria-hidden="true" /> {s.label}
                  </button>
                ))}
              </div>

              {combo !== null && combos !== undefined && (
                <div className="ptype-combo" data-testid="ptype-combo">
                  <h3 className="usage-h">{t("projectType.combo")}</h3>
                  <p className="small">
                    <strong>{combo.name}</strong> : {combo.steps.filter((s) => !s.optional).map((s) => combos.packs.find((p) => p.id === s.pack)?.name ?? s.pack).join(" + ")}
                  </p>
                  <p className="muted small">{combo.when}</p>
                  <button
                    type="button"
                    className="btn btn--soft btn--sm"
                    disabled={installer.busy !== null}
                    data-testid="ptype-combo-install"
                    onClick={() => void installer.run(combo.id, combo.name, "project", projectId)}
                  >
                    <Download size={14} aria-hidden="true" /> {t("packs.installCombo")}
                  </button>
                </div>
              )}

              <h3 className="usage-h">{t("projectType.profiles")}</h3>
              <div className="ptype-chips">
                {current.profiles.map((p) => (
                  <span key={`${p.role}-${p.tier}`} className="tag" data-testid="ptype-profile">
                    {t(`projectType.role.${p.role}` as "projectType.role.dev")} · {t(`projectType.tier.${p.tier}` as "projectType.tier.light")}
                  </span>
                ))}
              </div>

              <label className="field">
                <span>{t("projectType.instructions")}</span>
                <textarea
                  className="rules-editor mono"
                  rows={8}
                  value={text}
                  spellCheck={false}
                  data-testid="ptype-text"
                  onChange={(e) => {
                    setDraft(e.target.value);
                    setPreview(null);
                  }}
                />
              </label>
              <p className="mono small muted" data-testid="ptype-tokens">
                {t("projectType.tokens", { count: estimateTokens(text) })}
              </p>

              <div className="rules-files" role="group" aria-label={t("projectType.files")}>
                {RULE_FILES.map((f) => (
                  <label key={f} className="bench-check">
                    <input
                      type="checkbox"
                      checked={files.includes(f)}
                      data-testid={`ptype-file-${f}`}
                      onChange={() => {
                        setPreview(null);
                        setFiles((cur) => (cur.includes(f) ? cur.filter((x) => x !== f) : [...cur, f]));
                      }}
                    />
                    <span className="mono">{f}</span>
                  </label>
                ))}
              </div>
              <div className="rules-bar">
                <button
                  type="button"
                  className="btn btn--soft"
                  disabled={busy || files.length === 0 || text.trim() === ""}
                  data-testid="ptype-preview"
                  onClick={() => void showPreview()}
                >
                  <Eye size={14} aria-hidden="true" /> {t("projectType.preview")}
                </button>
                {applied !== null && (
                  <button type="button" className="btn btn--ghost" disabled={busy} data-testid="ptype-clear" onClick={() => void remove()}>
                    <Trash2 size={14} aria-hidden="true" /> {t("projectType.clear")}
                  </button>
                )}
              </div>
              {preview !== null && (
                <div className="rules-preview" data-testid="ptype-preview-box">
                  <h4 className="usage-h">{t("rules.previewTitle")}</h4>
                  {preview.map((d) => (
                    <DiffBlock key={d.file} d={d} />
                  ))}
                  <div className="rules-bar">
                    <button
                      type="button"
                      className="btn btn--primary"
                      disabled={busy}
                      data-testid="ptype-apply"
                      onClick={() => void apply()}
                    >
                      {t("projectType.apply")}
                    </button>
                    <button type="button" className="btn btn--ghost" onClick={() => setPreview(null)}>
                      {t("rules.cancel")}
                    </button>
                    {preview.every((d) => !d.changed) && <span className="muted small">{t("rules.nothingToDo")}</span>}
                  </div>
                </div>
              )}
            </div>
          )}
        </div>
      )}
    </section>
  );
}

export default ProjectTypePanel;
