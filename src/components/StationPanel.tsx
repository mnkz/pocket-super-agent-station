import { useState } from "react";
import InfoTip from "./InfoTip";
import { useTranslation } from "react-i18next";
import { ChevronDown, ChevronRight, Container, Copy, FileText, HardDrive, Palette, ShieldCheck, Wallet } from "lucide-react";
import DiskPanel from "./DiskPanel";
import SecretsSection from "./SecretsSection";
import ProjectRules from "./ProjectRules";
import { agentsRes } from "../hooks/data";
import { errMsg } from "../hooks/resource";
import { useToast } from "../hooks/useToast";
import {
  FAMILIES,
  MAX_AGENTS_CAP,
  MODES,
  PORT_BLOCK,
  envKey,
  stationEnvRes,
  stationRes,
  setVisualQuality,
  updateStation,
  visualQualityRes,
  type EnvVar,
  type Family,
  type CacheMode,
  type StationPatch,
} from "../hooks/station";

interface Props {
  projectId: number;
}

/** Champ de montant en dollars : enregistré à la sortie du champ ou sur Entrée ; vide retire le budget. */
function BudgetField({
  label,
  value,
  disabled,
  testId,
  onSave,
}: {
  label: string;
  value: number | null;
  disabled: boolean;
  testId: string;
  onSave: (v: number) => void;
}) {
  const [text, setText] = useState<string | null>(null);
  const shown = text ?? (value === null ? "" : String(value));
  const commit = () => {
    if (text === null) return;
    const n = text.trim() === "" ? 0 : Number(text.replace(",", "."));
    setText(null);
    if (Number.isFinite(n) && n >= 0 && n !== (value ?? 0)) onSave(n);
  };
  return (
    <label className="field field--narrow budget-field">
      <span>{label}</span>
      <span className="budget-input">
        <span className="muted" aria-hidden="true">$</span>
        <input
          type="text"
          inputMode="decimal"
          value={shown}
          disabled={disabled}
          data-testid={testId}
          placeholder="—"
          onChange={(e) => setText(e.target.value)}
          onBlur={commit}
          onKeyDown={(e) => {
            if (e.key === "Enter") commit();
          }}
        />
      </span>
    </label>
  );
}

const AGENT_COUNTS: readonly number[] = Array.from({ length: MAX_AGENTS_CAP }, (_, i) => i + 1);

function StationPanel({ projectId }: Props) {
  const { t } = useTranslation();
  const toast = useToast();
  const [open, setOpen] = useState<boolean>(true);
  const [saving, setSaving] = useState<boolean>(false);
  const [target, setTarget] = useState<string>("-");
  const settings = stationRes.use(projectId);
  const agents = agentsRes.use(projectId).data ?? [];
  const agentId = agents.find((a) => String(a.id) === target)?.id ?? null;
  const env = stationEnvRes.use(envKey(projectId, agentId));
  const s = settings.data;
  const visual = visualQualityRes.use(projectId).data ?? false;

  const save = async (patch: StationPatch) => {
    setSaving(true);
    try {
      await updateStation(projectId, patch);
    } catch (e) {
      toast.error(`${t("station.saveFailed")} : ${errMsg(e)}`);
    } finally {
      setSaving(false);
    }
  };

  const saveVisual = async (on: boolean) => {
    setSaving(true);
    try {
      await setVisualQuality(projectId, on);
    } catch (e) {
      toast.error(`${t("station.saveFailed")} : ${errMsg(e)}`);
    } finally {
      setSaving(false);
    }
  };

  const copy = async (text: string) => {
    try {
      await navigator.clipboard.writeText(text);
      toast.success(t("station.copied"));
    } catch (e) {
      toast.error(`${t("station.copyFailed")} : ${errMsg(e)}`);
    }
  };

  const reason = (code: string): string => {
    const [fam, mode] = code.split(".") as [Family | "port" | "ports" | "project" | "agent", CacheMode | undefined];
    if (mode === undefined || fam === "port" || fam === "ports" || fam === "project" || fam === "agent") {
      return t(`station.reasons.${fam === "port" || fam === "ports" || fam === "agent" ? fam : "project"}`);
    }
    return `${t(`station.families.${fam}`)} · ${t(`station.modes.${mode}`)}`;
  };

  const vars: EnvVar[] = env.data ?? [];

  return (
    <section className="usage station" aria-label={t("station.title")} aria-busy={saving}>
      <div className="usage-head">
        <button
          type="button"
          className="usage-toggle"
          aria-expanded={open}
          aria-controls="station-body"
          title={t("station.toggle")}
          onClick={() => setOpen((o) => !o)}
        >
          {open ? <ChevronDown size={14} aria-hidden="true" /> : <ChevronRight size={14} aria-hidden="true" />}
          <Container size={16} aria-hidden="true" />
          <h2 className="usage-title">{t("station.title")}</h2>
        </button>
        {s !== undefined && (
          <label className="switch station-switch">
            <input
              type="checkbox"
              role="switch"
              checked={s.isolation}
              disabled={saving}
              aria-label={t("station.isolation")}
              onChange={(e) => void save({ isolation: e.target.checked })}
            />
            <span className="switch-track" aria-hidden="true" />
          </label>
        )}
      </div>
      {open && (
        <div id="station-body" className="usage-body">
          {s === undefined && settings.loading && (
            <div className="skeleton-list" role="status" aria-label={t("station.loading")}>
              <span className="skeleton skeleton-line" />
              <span className="skeleton skeleton-line" />
            </div>
          )}
          {s === undefined && !settings.loading && settings.error !== "" && (
            <div className="empty-inline">
              <p role="alert" className="alert">{`${t("station.loadFailed")} : ${settings.error}`}</p>
              <button type="button" className="btn btn--soft" onClick={() => void settings.reload()}>
                {t("projects.retry")}
              </button>
            </div>
          )}
          {s !== undefined && (
            <>
              <p className="muted small">{s.isolation ? t("station.isolationOn") : t("station.isolationOff")}</p>
              <div className="station-grid">
                <ul className="station-modes">
                  {FAMILIES.map((f: Family) => (
                    <li key={f} className="station-mode-row">
                      <span>{t(`station.families.${f}`)}</span>
                      <div className="seg" role="group" aria-label={t(`station.families.${f}`)}>
                        {MODES.map((m: CacheMode) => (
                          <button
                            key={m}
                            type="button"
                            aria-pressed={s.modes[f] === m}
                            disabled={saving || !s.isolation}
                            onClick={() => void save({ modes: { [f]: m } })}
                          >
                            {t(`station.modes.${m}`)}
                          </button>
                        ))}
                      </div>
                    </li>
                  ))}
                </ul>
                <dl className="station-facts">
                  <div>
                    <dt>{t("station.maxAgents")}</dt>
                    <dd>
                      <div className="seg" role="group" aria-label={t("station.maxAgents")}>
                        {AGENT_COUNTS.map((n) => (
                          <button
                            key={n}
                            type="button"
                            aria-pressed={s.maxAgents === n}
                            disabled={saving}
                            onClick={() => void save({ maxAgents: n })}
                          >
                            {n}
                          </button>
                        ))}
                      </div>
                    </dd>
                  </div>
                  <div>
                    <dt>{t("station.ports")}</dt>
                    <dd className="mono">
                      {s.basePort === null ? "—" : `${s.basePort}–${s.basePort + PORT_BLOCK - 1}`}
                    </dd>
                  </div>
                </dl>
              </div>
              <div className="station-budget">
                <h3 className="usage-h with-icon">
                  <Wallet size={14} aria-hidden="true" />
                  {t("budget.title")}
                </h3>
                <p className="muted small">{t("budget.hint")}</p>
                <div className="budget-fields">
                  <BudgetField
                    label={t("budget.perAgent")}
                    value={s.agentBudgetUsd}
                    disabled={saving}
                    testId="budget-agent"
                    onSave={(v) => void save({ agentBudgetUsd: v })}
                  />
                  <BudgetField
                    label={t("budget.perDay")}
                    value={s.dayBudgetUsd}
                    disabled={saving}
                    testId="budget-day"
                    onSave={(v) => void save({ dayBudgetUsd: v })}
                  />
                  <div className="field field--narrow budget-field">
                    <span>{t("budget.atLimit")}</span>
                    <div className="seg" role="group" aria-label={t("budget.atLimit")}>
                      {(["warn", "stop"] as const).map((m) => (
                        <button
                          key={m}
                          type="button"
                          aria-pressed={s.budgetMode === m}
                          disabled={saving}
                          onClick={() => void save({ budgetMode: m })}
                        >
                          {t(`budget.mode.${m}`)}
                        </button>
                      ))}
                    </div>
                  </div>
                </div>
                <p className="muted small">{s.budgetMode === "stop" ? t("budget.modeStopHint") : t("budget.modeWarnHint")}</p>
              </div>
              <div className="station-trust" data-testid="station-trust">
                <h3 className="usage-h with-icon">
                  <ShieldCheck size={14} aria-hidden="true" />
                  {t("station.trustTitle")}
                </h3>
                <div className="field field--narrow budget-field">
                  <span>{t("station.trustLabel")}</span>
                  <div className="seg" role="group" aria-label={t("station.trustLabel")}>
                    {([false, true] as const).map((v) => (
                      <button
                        key={String(v)}
                        type="button"
                        aria-pressed={s.trustRepo === v}
                        disabled={saving}
                        data-testid={`trust-repo-${v ? "on" : "off"}`}
                        onClick={() => void save({ trustRepo: v })}
                      >
                        {t(v ? "trust.on" : "trust.off")}
                      </button>
                    ))}
                  </div>
                </div>
                <p className="muted small">{t("station.trustHint")}</p>
              </div>
              <div className="station-spec" data-testid="station-spec">
                <h3 className="usage-h with-icon">
                  <FileText size={14} aria-hidden="true" />
                  {t("station.specTitle")}
                  <InfoTip label={t("station.specTitle")}>{t("station.specHint")}</InfoTip>
                </h3>
                <div className="field field--narrow budget-field">
                  <span>{t("station.specLabel")}</span>
                  <div className="seg" role="group" aria-label={t("station.specLabel")}>
                    {([false, true] as const).map((v) => (
                      <button
                        key={String(v)}
                        type="button"
                        aria-pressed={s.specFirst === v}
                        disabled={saving}
                        data-testid={`spec-first-${v ? "on" : "off"}`}
                        onClick={() => void save({ specFirst: v })}
                      >
                        {t(v ? "trust.on" : "trust.off")}
                      </button>
                    ))}
                  </div>
                </div>
              </div>
              <div className="station-spec" data-testid="station-visual">
                <h3 className="usage-h with-icon">
                  <Palette size={14} aria-hidden="true" />
                  {t("station.visualTitle")}
                  <InfoTip label={t("station.visualTitle")}>{t("station.visualHint")}</InfoTip>
                </h3>
                <div className="field field--narrow budget-field">
                  <span>{t("station.visualLabel")}</span>
                  <div className="seg" role="group" aria-label={t("station.visualLabel")}>
                    {([false, true] as const).map((v) => (
                      <button
                        key={String(v)}
                        type="button"
                        aria-pressed={visual === v}
                        disabled={saving}
                        data-testid={`visual-quality-${v ? "on" : "off"}`}
                        onClick={() => void saveVisual(v)}
                      >
                        {t(v ? "trust.on" : "trust.off")}
                      </button>
                    ))}
                  </div>
                </div>
              </div>
              <div className="station-disk">
                <h3 className="usage-h with-icon">
                  <HardDrive size={14} aria-hidden="true" />
                  {t("disk.title")}
                </h3>
                <DiskPanel projectId={projectId} />
              </div>
              <SecretsSection projectId={projectId} />
              <ProjectRules projectId={projectId} />
              <div className="station-env">
                <div className="station-env-head">
                  <h3 className="usage-h">{t("station.envTitle")}</h3>
                  <label className="station-target">
                    <span className="muted small">{t("station.envFor")}</span>
                    <select value={agentId === null ? "-" : target} onChange={(e) => setTarget(e.target.value)}>
                      <option value="-">{t("station.targetProject")}</option>
                      {agents.map((a) => (
                        <option key={a.id} value={String(a.id)}>
                          {a.name}
                        </option>
                      ))}
                    </select>
                  </label>
                </div>
                {env.data === undefined && env.loading && (
                  <span className="skeleton skeleton-line" role="status" aria-label={t("station.loading")} />
                )}
                {env.data === undefined && !env.loading && env.error !== "" && (
                  <p role="alert" className="alert">{`${t("station.loadFailed")} : ${env.error}`}</p>
                )}
                {env.data !== undefined && vars.length === 0 && (
                  <p className="muted small">{t("station.envEmpty")}</p>
                )}
                {vars.length > 0 && (
                  <ul className="station-env-list">
                    {vars.map((v) => (
                      <li key={v.name} className="station-env-row">
                        <span className="mono station-env-name">{v.name}</span>
                        <span className="mono station-env-value" title={v.value}>
                          {v.value}
                        </span>
                        <span className="muted small station-env-reason">{reason(v.reason)}</span>
                        <button
                          type="button"
                          className="icon-btn"
                          aria-label={t("station.copyLabel", { name: v.name })}
                          title={t("station.copy")}
                          onClick={() => void copy(v.value)}
                        >
                          <Copy size={13} aria-hidden="true" />
                        </button>
                      </li>
                    ))}
                  </ul>
                )}
              </div>
            </>
          )}
        </div>
      )}
    </section>
  );
}

export default StationPanel;
