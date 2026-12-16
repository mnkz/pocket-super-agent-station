import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import type { TFunction } from "i18next";
import "../palette.css";
import { useIntent } from "../hooks/intents";
import { modelCatalogRes, skillsRes } from "../hooks/profiles";
import { errMsg } from "../hooks/resource";
import {
  presetsRes,
  stationCreate,
  stationGet,
  stationUpdate,
  type StationInput,
} from "../hooks/station";

/** Libellé ou description d'un preset : clé i18n si elle commence par `preset.`, sinon texte brut. */
const presetText = (t: TFunction, v: string): string => (v.startsWith("preset.") ? t(v, { defaultValue: v }) : v);

/** Valeur lue dans le TOML figé d'une station (`cli = "x"`), `null` si absente. */
function tomlString(toml: string, key: string): string | null {
  const m = new RegExp(`^${key}\\s*=\\s*"([^"]*)"`, "m").exec(toml);
  return m ? m[1] : null;
}

function tomlList(toml: string, key: string): string[] {
  const m = new RegExp(`^${key}\\s*=\\s*\\[([^\\]]*)\\]`, "m").exec(toml);
  return m ? [...m[1].matchAll(/"([^"]*)"/g)].map((x) => x[1]) : [];
}

/** Modale « Nouvelle station » (création) ou « Modifier la station » (intention `newStation` avec `stationId`). */
function NewStationDialog({ projectId }: { projectId: number | null }) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const [editId, setEditId] = useState<number | null>(null);
  const [name, setName] = useState("");
  const [presetId, setPresetId] = useState("");
  const [cli, setCli] = useState("");
  const [model, setModel] = useState("");
  const [skills, setSkills] = useState<string[]>([]);
  const [budget, setBudget] = useState("");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const ref = useRef<HTMLDivElement>(null);

  const presets = presetsRes.use(open ? 0 : null);
  const catalog = modelCatalogRes.use(open ? "all" : null);
  const skillList = skillsRes.use(open ? projectId : null);

  useIntent("newStation", projectId, (i) => {
    setError("");
    setBusy(false);
    setEditId(i.stationId ?? null);
    setName("");
    setCli("");
    setModel("");
    setSkills([]);
    setBudget("");
    setPresetId("");
    setOpen(true);
    if (i.stationId === undefined) return;
    void stationGet(i.stationId)
      .then((s) => {
        setName(s.name ?? "");
        setPresetId(s.presetId);
        setCli(tomlString(s.presetToml, "cli") ?? "");
        setModel(tomlString(s.presetToml, "model") ?? "");
        setSkills(tomlList(s.presetToml, "skills"));
        setBudget(s.budgetUsd === null ? "" : String(s.budgetUsd));
      })
      .catch((e) => setError(t("newStation.errOther", { msg: errMsg(e) })));
  });

  const list = presets.data ?? [];
  // Création : le preset par défaut tant que rien n'est choisi.
  const chosen = presetId || list.find((p) => p.default)?.id || "";
  const base = list.find((p) => p.id === chosen);
  const clis = Object.keys(catalog.data ?? {});
  const effCli = cli || base?.cli || "claude";
  const models = catalog.data?.[effCli] ?? [];

  useEffect(() => {
    if (!open) return;
    ref.current?.focus();
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.preventDefault();
      e.stopPropagation();
      setOpen(false);
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [open]);

  if (!open || projectId === null) return null;

  const submit = async () => {
    const trimmed = budget.trim().replace(",", ".");
    const usd = trimmed === "" ? null : Number(trimmed);
    if (usd !== null && (!Number.isFinite(usd) || usd < 0)) {
      setError(t("newStation.errBudget"));
      return;
    }
    const input: StationInput = {
      name,
      presetId: chosen,
      cli: cli || null,
      model: model || null,
      skills,
      budgetUsd: usd,
    };
    setBusy(true);
    setError("");
    try {
      if (editId === null) await stationCreate(projectId, input);
      else await stationUpdate(editId, input);
      setOpen(false);
    } catch (e) {
      const m = errMsg(e);
      setError(
        m === "station_name_taken"
          ? t("newStation.errTaken")
          : m === "station_name_empty"
            ? t("newStation.errEmpty")
            : t("newStation.errOther", { msg: m }),
      );
    } finally {
      setBusy(false);
    }
  };

  const toggleSkill = (s: string) =>
    setSkills((cur) => (cur.includes(s) ? cur.filter((x) => x !== s) : [...cur, s]));

  return (
    <div
      className="palette-backdrop"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) setOpen(false);
      }}
    >
      <div
        ref={ref}
        className="palette discard-dialog"
        role="dialog"
        aria-modal="true"
        aria-labelledby="new-station-title"
        tabIndex={-1}
        data-testid="new-station-dialog"
      >
        <h2 id="new-station-title" className="small">
          {t(editId === null ? "newStation.title" : "newStation.titleEdit")}
        </h2>
        <form
          className="stack"
          onSubmit={(e) => {
            e.preventDefault();
            void submit();
          }}
        >
          <label className="field">
            <span>{t("newStation.name")}</span>
            <input
              autoFocus
              value={name}
              placeholder={t("newStation.namePlaceholder")}
              disabled={busy}
              data-testid="new-station-name"
              onChange={(e) => {
                setName(e.target.value);
                setError("");
              }}
            />
          </label>
          <fieldset className="field" disabled={busy}>
            <legend>{t("newStation.preset")}</legend>
            {list.map((p) => (
              <label key={p.id} className="field" data-testid={`new-station-preset-${p.id}`}>
                <span>
                  <input
                    type="radio"
                    name="new-station-preset"
                    checked={chosen === p.id}
                    onChange={() => setPresetId(p.id)}
                  />{" "}
                  {presetText(t, p.name)}
                </span>
                <span className="small muted">{presetText(t, p.description)}</span>
              </label>
            ))}
            {editId !== null && <span className="small muted">{t("newStation.presetHint")}</span>}
          </fieldset>
          <label className="field">
            <span>{t("newStation.cli")}</span>
            <select value={cli} disabled={busy} onChange={(e) => { setCli(e.target.value); setModel(""); }}>
              <option value="">{t("newStation.cliDefault")}</option>
              {clis.map((c) => (
                <option key={c} value={c}>
                  {c}
                </option>
              ))}
            </select>
          </label>
          <label className="field">
            <span>{t("newStation.model")}</span>
            <select value={model} disabled={busy} onChange={(e) => setModel(e.target.value)}>
              <option value="">{t("newStation.modelDefault")}</option>
              {models.map((m) => (
                <option key={m.id} value={m.id}>
                  {m.label}
                </option>
              ))}
            </select>
          </label>
          <fieldset className="field" disabled={busy}>
            <legend>{t("newStation.skills")}</legend>
            {(skillList.data ?? []).length === 0 && <span className="small muted">{t("newStation.skillsNone")}</span>}
            {(skillList.data ?? []).map((s) => (
              <label key={s.name} className="field">
                <span>
                  <input type="checkbox" checked={skills.includes(s.name)} onChange={() => toggleSkill(s.name)} /> {s.name}
                </span>
              </label>
            ))}
          </fieldset>
          <label className="field">
            <span>{t("newStation.budget")}</span>
            <input
              inputMode="decimal"
              value={budget}
              placeholder={t("newStation.budgetPlaceholder")}
              disabled={busy}
              onChange={(e) => setBudget(e.target.value)}
            />
          </label>
          {error !== "" && (
            <p role="alert" className="small" data-testid="new-station-error">
              {error}
            </p>
          )}
          <div className="chat-done-actions">
            <button type="submit" className="btn btn--primary btn--sm" disabled={busy} data-testid="new-station-ok">
              {t(editId === null ? "newStation.create" : "newStation.save")}
            </button>
            <button type="button" className="btn btn--soft btn--sm" onClick={() => setOpen(false)}>
              {t("newStation.cancel")}
            </button>
          </div>
        </form>
      </div>
    </div>
  );
}

export default NewStationDialog;
