import { useState } from "react";
import { useTranslation } from "react-i18next";
import { ChevronDown, ChevronRight, Container, Copy, HardDrive } from "lucide-react";
import DiskPanel from "./DiskPanel";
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
  updateStation,
  type EnvVar,
  type Family,
  type CacheMode,
  type StationPatch,
} from "../hooks/station";

interface Props {
  projectId: number;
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
              <div className="station-disk">
                <h3 className="usage-h with-icon">
                  <HardDrive size={14} aria-hidden="true" />
                  {t("disk.title")}
                </h3>
                <DiskPanel projectId={projectId} />
              </div>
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
