import { useState } from "react";
import InfoTip from "./InfoTip";
import { ask } from "@tauri-apps/plugin-dialog";
import { useTranslation } from "react-i18next";
import { Copy, Loader2, Pencil, Plus, RotateCcw, Trash2 } from "lucide-react";
import { clisRes } from "../hooks/data";
import {
  PERMISSION_MODES,
  deleteProfile,
  CONTEXT_MODES,
  addProfileFromPreset,
  presetsRes,
  profileContextRes,
  profilesRes,
  resetBuiltinProfiles,
  saveProfileContext,
  saveProfile,
  skillsRes,
  type ContextMode,
  type PermissionMode,
  type Profile,
} from "../hooks/profiles";
import { errMsg } from "../hooks/resource";
import { useToast } from "../hooks/useToast";
import ModelSelect from "./ModelSelect";
import RoleBadge from "./RoleBadge";

interface Draft {
  name: string;
  cliId: string;
  model: string;
  permissionMode: PermissionMode;
  instructions: string;
  skills: string[];
}

const toDraft = (p: Profile): Draft => ({
  name: p.name,
  cliId: p.cliId,
  model: p.model ?? "",
  permissionMode: p.permissionMode,
  instructions: p.instructions,
  skills: p.skills,
});

function ProfileEditor({ profile, onDone }: { profile: Profile; onDone: () => void }) {
  const { t } = useTranslation();
  const toast = useToast();
  const clis = clisRes.use("all").data ?? [];
  const skills = skillsRes.use(0);
  const [draft, setDraft] = useState<Draft>(toDraft(profile));
  const [busy, setBusy] = useState<boolean>(false);
  const stored = profileContextRes.use("all").data?.find((c) => c.profileId === profile.id);
  const [ctxEdit, setCtxEdit] = useState<{ context: ContextMode; effortByTier: boolean } | null>(null);
  const ctx = ctxEdit ?? { context: stored?.context ?? "off", effortByTier: stored?.effortByTier ?? false };
  const set = <K extends keyof Draft>(k: K, v: Draft[K]) => setDraft((d) => ({ ...d, [k]: v }));
  const installed = skills.data ?? [];
  // Les skills choisies mais introuvables restent visibles pour pouvoir les retirer.
  const missing = draft.skills.filter((n) => !installed.some((s) => s.name === n));
  const cliOptions = clis.some((c) => c.id === draft.cliId)
    ? clis
    : [...clis, { id: draft.cliId, name: draft.cliId }];

  const toggle = (name: string, on: boolean) =>
    set("skills", on ? [...draft.skills, name] : draft.skills.filter((n) => n !== name));

  const save = async () => {
    setBusy(true);
    try {
      await saveProfile({
        id: profile.id,
        name: draft.name,
        role: profile.role,
        cliId: draft.cliId,
        model: draft.model.trim() === "" ? null : draft.model.trim(),
        permissionMode: draft.permissionMode,
        extraArgs: profile.extraArgs,
        instructions: draft.instructions,
        skills: draft.skills,
      });
      if (ctxEdit !== null) await saveProfileContext(profile.id, ctxEdit.context, ctxEdit.effortByTier);
      toast.success(t("profiles.saved", { name: draft.name.trim() }));
      onDone();
    } catch (e) {
      toast.error(`${t("profiles.saveFailed")} : ${errMsg(e)}`);
    } finally {
      setBusy(false);
    }
  };

  return (
    <form
      className="profile-editor"
      onSubmit={(e) => {
        e.preventDefault();
        void save();
      }}
    >
      <label className="field">
        <span>{t("profiles.name")}</span>
        <input value={draft.name} disabled={busy} onChange={(e) => set("name", e.target.value)} />
      </label>
      <div className="profile-grid">
        <label className="field">
          <span>{t("profiles.cli")}</span>
          <select value={draft.cliId} disabled={busy} onChange={(e) => set("cliId", e.target.value)}>
            {cliOptions.map((c) => (
              <option key={c.id} value={c.id}>
                {c.name}
              </option>
            ))}
          </select>
        </label>
        <label className="field">
          <span>{t("profiles.model")}</span>
          <ModelSelect cliId={draft.cliId} value={draft.model} disabled={busy} onChange={(v) => set("model", v)} />
        </label>
      </div>
      <div className="field">
        <span id={`perm-${profile.id}`}>{t("profiles.permissions")}</span>
        <div className="seg seg--wide" role="group" aria-labelledby={`perm-${profile.id}`}>
          {PERMISSION_MODES.map((m) => (
            <button
              key={m}
              type="button"
              disabled={busy}
              aria-pressed={draft.permissionMode === m}
              onClick={() => set("permissionMode", m)}
            >
              {t(`profiles.mode.${m}`)}
            </button>
          ))}
        </div>
        <span className="muted small">{t(`profiles.modeHint.${draft.permissionMode}`)}</span>
      </div>
      <div className="field" data-testid="profile-context">
        <span id={`ctx-${profile.id}`}>{t("profiles.context.label")}</span>
        <InfoTip>{t("infotip.context")}</InfoTip>
        <div className="seg seg--wide" role="group" aria-labelledby={`ctx-${profile.id}`}>
          {CONTEXT_MODES.map((m) => (
            <button
              key={m}
              type="button"
              disabled={busy}
              aria-pressed={ctx.context === m}
              onClick={() => setCtxEdit({ ...ctx, context: m })}
            >
              {t(`profiles.context.${m}`)}
            </button>
          ))}
        </div>
        <span className="muted small">{t(`profiles.context.hint.${ctx.context}`)}</span>
        <label className="skill-row">
          <input
            type="checkbox"
            checked={ctx.effortByTier}
            disabled={busy}
            onChange={(e) => setCtxEdit({ ...ctx, effortByTier: e.target.checked })}
          />
          <span className="skill-text">
            <span className="skill-name">{t("profiles.context.effort")}</span>
            <InfoTip>{t("infotip.effort")}</InfoTip>
            <span className="muted small">{t("profiles.context.effortHint")}</span>
          </span>
        </label>
      </div>
      <label className="field">
        <span>{t("profiles.instructions")}</span>
        <textarea
          rows={7}
          value={draft.instructions}
          disabled={busy}
          onChange={(e) => set("instructions", e.target.value)}
        />
      </label>
      <fieldset className="field profile-skills">
        <legend>{t("profiles.skills")}</legend>
        {skills.data === undefined && skills.loading && <Loader2 size={12} className="spin" aria-hidden="true" />}
        {skills.data !== undefined && installed.length === 0 && missing.length === 0 && (
          <span className="muted small">{t("profiles.noSkills")}</span>
        )}
        {installed.map((s) => (
          <label key={s.name} className="skill-row">
            <input
              type="checkbox"
              checked={draft.skills.includes(s.name)}
              disabled={busy}
              onChange={(e) => toggle(s.name, e.target.checked)}
            />
            <span className="skill-text">
              <span className="skill-name">{s.name}</span>
              <span className="muted small">{s.description}</span>
            </span>
          </label>
        ))}
        {missing.map((n) => (
          <label key={n} className="skill-row">
            <input type="checkbox" checked disabled={busy} onChange={(e) => toggle(n, e.target.checked)} />
            <span className="skill-text">
              <span className="skill-name">{n}</span>
              <span className="muted small">{t("profiles.skillMissing")}</span>
            </span>
          </label>
        ))}
      </fieldset>
      <div className="row-actions">
        <button type="button" className="btn btn--ghost" disabled={busy} onClick={onDone}>
          {t("profiles.cancel")}
        </button>
        <button type="submit" className="btn btn--primary" disabled={busy || draft.name.trim() === ""} aria-busy={busy}>
          {busy && <Loader2 size={14} className="spin" aria-hidden="true" />}
          {t("profiles.save")}
        </button>
      </div>
    </form>
  );
}

function ProfilesPanel() {
  const { t } = useTranslation();
  const toast = useToast();
  const state = profilesRes.use("all");
  const clis = clisRes.use("all").data ?? [];
  const presets = presetsRes.use("all").data ?? [];
  const [editing, setEditing] = useState<number | null>(null);
  const [busy, setBusy] = useState<boolean>(false);
  const [presetsOpen, setPresetsOpen] = useState<boolean>(false);
  const profiles = state.data ?? [];

  const run = async (fn: () => Promise<void>, failed: string) => {
    setBusy(true);
    try {
      await fn();
    } catch (e) {
      toast.error(`${failed} : ${errMsg(e)}`);
    } finally {
      setBusy(false);
    }
  };

  const addPreset = (id: string) =>
    run(async () => {
      const created = await addProfileFromPreset(id);
      setPresetsOpen(false);
      setEditing(created.id);
      toast.success(t("profiles.presets.added", { name: created.name }));
    }, t("profiles.saveFailed"));

  const duplicate = (p: Profile) =>
    run(async () => {
      const copy = await saveProfile({
        name: t("profiles.copyName", { name: p.name }),
        role: p.role,
        cliId: p.cliId,
        model: p.model,
        permissionMode: p.permissionMode,
        extraArgs: p.extraArgs,
        instructions: p.instructions,
        skills: p.skills,
      });
      setEditing(copy.id);
    }, t("profiles.saveFailed"));

  const remove = async (p: Profile) => {
    if (!(await ask(t("profiles.confirmDelete", { name: p.name })))) return;
    await run(async () => {
      await deleteProfile(p.id);
      if (editing === p.id) setEditing(null);
    }, t("profiles.deleteFailed"));
  };

  const reset = async () => {
    if (!(await ask(t("profiles.confirmReset")))) return;
    await run(async () => {
      await resetBuiltinProfiles();
      setEditing(null);
      toast.success(t("profiles.resetDone"));
    }, t("profiles.resetFailed"));
  };

  return (
    <>
      <p className="muted small">{t("profiles.hint")}</p>
      {state.data === undefined && state.loading && (
        <div className="skeleton-list" role="status" aria-label={t("profiles.loading")}>
          <span className="skeleton skeleton-row" />
          <span className="skeleton skeleton-row" />
        </div>
      )}
      {state.data === undefined && !state.loading && state.error !== "" && (
        <p role="alert" className="alert">{`${t("profiles.loadFailed")} : ${state.error}`}</p>
      )}
      <ul className="cli-cards">
        {profiles.map((p) => (
          <li key={p.id} className="cli-card profile-card">
            <div className="cli-card-head">
              <strong className="cli-card-name">{p.name}</strong>
              <RoleBadge role={p.role} />
              <span className="badge">{clis.find((c) => c.id === p.cliId)?.name ?? p.cliId}</span>
              {p.builtin && <span className="tag">{t("profiles.builtin")}</span>}
              <span className="profile-actions">
                <button
                  type="button"
                  className="icon-btn"
                  aria-label={t("profiles.edit", { name: p.name })}
                  title={t("profiles.editShort")}
                  aria-expanded={editing === p.id}
                  disabled={busy}
                  onClick={() => setEditing(editing === p.id ? null : p.id)}
                >
                  <Pencil size={13} aria-hidden="true" />
                </button>
                <button
                  type="button"
                  className="icon-btn"
                  aria-label={t("profiles.duplicate", { name: p.name })}
                  title={t("profiles.duplicateShort")}
                  disabled={busy}
                  onClick={() => void duplicate(p)}
                >
                  <Copy size={13} aria-hidden="true" />
                </button>
                {!p.builtin && (
                  <button
                    type="button"
                    className="icon-btn icon-btn--danger"
                    aria-label={t("profiles.delete", { name: p.name })}
                    title={t("profiles.deleteShort")}
                    disabled={busy}
                    onClick={() => void remove(p)}
                  >
                    <Trash2 size={13} aria-hidden="true" />
                  </button>
                )}
              </span>
            </div>
            <p className="cli-card-meta muted small">
              {t(`profiles.mode.${p.permissionMode}`)}
              {p.model !== null && ` · ${p.model}`}
              {p.skills.length > 0 && ` · ${p.skills.join(", ")}`}
            </p>
            {editing === p.id && <ProfileEditor key={p.id} profile={p} onDone={() => setEditing(null)} />}
          </li>
        ))}
      </ul>
      {presetsOpen && (
        <ul className="cli-cards" aria-label={t("profiles.presets.title")}>
          {presets.map((p) => (
            <li key={p.id} className="cli-card profile-card">
              <div className="cli-card-head">
                <strong className="cli-card-name">{p.name}</strong>
                <RoleBadge role={p.role} />
                <span className="badge">{p.cliName}</span>
                <span className="profile-actions">
                  <button
                    type="button"
                    className="btn btn--soft"
                    disabled={busy || p.unavailable !== null}
                    title={p.unavailable === null ? undefined : t(`profiles.presets.unavailable.${p.unavailable}`, { cli: p.cliName })}
                    onClick={() => void addPreset(p.id)}
                  >
                    {t("profiles.presets.use")}
                  </button>
                </span>
              </div>
              <p className="cli-card-meta muted small">{p.description}</p>
            </li>
          ))}
        </ul>
      )}
      <div className="row-actions">
        <button
          type="button"
          className="btn btn--soft"
          aria-expanded={presetsOpen}
          disabled={busy}
          onClick={() => setPresetsOpen(!presetsOpen)}
        >
          <Plus size={14} aria-hidden="true" /> {t("profiles.presets.add")}
        </button>
        <button type="button" className="btn btn--soft" disabled={busy} onClick={() => void reset()}>
          <RotateCcw size={14} aria-hidden="true" /> {t("profiles.reset")}
        </button>
      </div>
    </>
  );
}

export default ProfilesPanel;
