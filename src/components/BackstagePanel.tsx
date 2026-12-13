import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { X } from "lucide-react";
import "../backstage.css";
import InfoTip from "./InfoTip";
import { agentBackstage, type Backstage } from "../hooks/backstage";
import { errMsg } from "../hooks/resource";

interface Props {
  agentId: number;
  onClose: () => void;
  /** Rafraîchit le coût et le quota quand la valeur change. */
  refreshKey?: number;
}

const SETTING_ORDER = ["context", "skillsKept", "routing", "effort", "compact", "web", "mcp", "ponytail"] as const;

const money = (v: number): string => `$${v.toFixed(v < 1 ? 3 : 2)}`;

/** Coulisses d'un agent : de la demande au coût, avec ce qui a vraiment été passé à la CLI. */
export default function BackstagePanel({ agentId, onClose, refreshKey = 0 }: Props) {
  const { t } = useTranslation();
  const [data, setData] = useState<Backstage | null>(null);
  const [error, setError] = useState<string | null>(null);

  // Échap ferme le panneau même si le focus est resté sur le bouton d'ouverture.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  useEffect(() => {
    let alive = true;
    agentBackstage(agentId)
      .then((d) => {
        if (!alive) return;
        setError(null);
        setData(d);
      })
      .catch((e: unknown) => {
        if (alive) setError(errMsg(e));
      });
    return () => {
      alive = false;
    };
  }, [agentId, refreshKey]);

  const shell = (body: React.ReactNode) => (
    <section className="backstage" data-testid="backstage" aria-label={t("backstage.title")}>
      <div className="backstage-head">
        <strong>{t("backstage.title")}</strong>
        <button type="button" className="icon-btn" aria-label={t("backstage.close")} data-testid="backstage-close" onClick={onClose}>
          <X size={14} aria-hidden="true" />
        </button>
      </div>
      {body}
    </section>
  );

  if (error !== null) return shell(<p className="alert alert--warn small">{error}</p>);
  if (data === null) return shell(<p className="muted small">{t("backstage.loading")}</p>);

  const on = (id: string) => data.settings.find((s) => s.id === id);
  const tierLabel = data.tier === null ? t("backstage.tier.none") : t(`backstage.tier.${data.tier}`);
  const preferred = data.skills.filter((s) => s.preferred);

  return shell(
    <>
      {!data.launched && <p className="muted small">{t("backstage.preview")}</p>}
      <ol className="backstage-flow">
        <li className="backstage-step" data-testid="backstage-request">
          <h4>{t("backstage.step.request")}</h4>
          <p className="small">
            {t("backstage.requestLine", { agent: data.agentName, profile: data.profileName ?? t("backstage.noProfile") })}
          </p>
          <p className="small">
            {t("backstage.tierLabel")} : <strong>{tierLabel}</strong>{" "}
            <InfoTip label={t("backstage.tierLabel")}>{t("backstage.tierTip")}</InfoTip>
          </p>
        </li>

        <li className="backstage-step" data-testid="backstage-cli">
          <h4>{t("backstage.step.cli")}</h4>
          <p className="small">
            <strong>{data.cliName ?? t("backstage.noCli")}</strong>
            {data.cliVersion !== null && <span className="muted mono"> {data.cliVersion}</span>}
          </p>
          <p className="small" data-testid="backstage-model" data-reason={data.modelReason}>
            {t("backstage.modelLabel")} : <strong className="mono">{data.model ?? t("backstage.modelDefault")}</strong>
            <span className="muted"> · {t(`backstage.reason.${data.modelReason}`)}</span>
          </p>
          {data.effort !== null && (
            <p className="small">
              {t("backstage.effortLabel")} : <strong className="mono">{data.effort}</strong>
            </p>
          )}
        </li>

        <li className="backstage-step" data-testid="backstage-settings">
          <h4>{t("backstage.step.settings")}</h4>
          <div className="backstage-chips">
            {SETTING_ORDER.map((id) => {
              const s = on(id);
              const active = s?.active === true;
              return (
                <span key={id} className="backstage-chip" data-active={active} data-testid={`backstage-chip-${id}`}>
                  {t(`backstage.setting.${id}.name`)}
                  {s?.detail != null && <span className="muted mono">&nbsp;{s.detail}</span>}
                  <span className="sr-only">{active ? t("backstage.on") : t("backstage.off")}</span>
                  <InfoTip label={t(`backstage.setting.${id}.name`)}>
                    <p>{t(`backstage.setting.${id}.tip`)}</p>
                    <p className="muted">{t(`backstage.setting.${id}.gain`, { pct: Math.abs(data.packCostPct), ok: data.packOk, total: data.packTotal, date: data.packDate })}</p>
                    <p>
                      <strong>{active ? t("backstage.on") : t("backstage.off")}</strong>
                    </p>
                  </InfoTip>
                </span>
              );
            })}
          </div>
        </li>

        <li className="backstage-step" data-testid="backstage-skills">
          <h4>
            {t("backstage.step.skills")}{" "}
            <InfoTip label={t("backstage.skillsHow")} testId="backstage-skills-tip">
              {t("backstage.skillsHowTip")}
            </InfoTip>
          </h4>
          {!data.skillsVisible && <p className="small">{t("backstage.skillsCut")}</p>}
          {data.skillsVisible && data.skills.length === 0 && <p className="muted small">{t("backstage.skillsNone")}</p>}
          {data.skillsVisible && data.skills.length > 0 && (
            <ul className="backstage-list small">
              {data.skills.map((s) => (
                <li key={`${s.source}/${s.name}`} data-testid="backstage-skill">
                  <strong>{s.name}</strong>{" "}
                  <span className="tag">{t(`backstage.source.${s.source}`)}</span>
                  {s.viaLibrary && <span className="tag">{t("backstage.source.library")}</span>}
                  {s.preferred && <span className="tag tag--live">{t("backstage.preferred")}</span>}
                </li>
              ))}
            </ul>
          )}
          {preferred.length > 0 && <p className="muted small">{t("backstage.preferredNote", { names: preferred.map((s) => s.name).join(", ") })}</p>}
        </li>

        <li className="backstage-step" data-testid="backstage-compartment">
          <h4>{t("backstage.step.compartment")}</h4>
          <p className="small">
            {t("backstage.branch")} : <span className="mono">{data.branch}</span> <span className="muted">← {data.baseBranch}</span>
          </p>
          <p className="small">
            {t("backstage.worktree")} : <span className="mono">{data.worktree}</span>
          </p>
          <p className="small">
            {t("backstage.ports")} : <span className="mono">{data.ports.length > 0 ? data.ports.join(", ") : t("backstage.none")}</span>
          </p>
          <p className="small">
            {t("backstage.secrets")} :{" "}
            <span className="mono">{data.secrets.length > 0 ? data.secrets.join(", ") : t("backstage.none")}</span>
            {data.secrets.length > 0 && <span className="muted"> ({t("backstage.namesOnly")})</span>}
          </p>
          {data.permissionMode !== "" && (
            <p className="small">
              {t("backstage.autonomy")} : <strong>{t(`backstage.permission.${data.permissionMode}` as "backstage.permission.ask")}</strong>
            </p>
          )}
        </li>

        <li className="backstage-step" data-testid="backstage-cost">
          <h4>{t("backstage.step.cost")}</h4>
          <p className="small">
            {data.costUsd === null ? t("backstage.costUnknown") : <strong>{money(data.costUsd)}</strong>}
            {data.quotaPercent !== null && (
              <span className="muted">
                {" "}
                · {t("backstage.quota", { pct: Math.round(data.quotaPercent), label: data.quotaLabel ?? "" })}
              </span>
            )}
          </p>
        </li>
      </ol>
      <details className="backstage-args" data-testid="backstage-args">
        <summary className="small">{t("backstage.technical")}</summary>
        <p className="muted small mono">{data.program ?? t("backstage.noCli")}</p>
        <pre className="mono" data-testid="backstage-args-text">{data.args.length > 0 ? data.args.join("\n") : t("backstage.none")}</pre>
      </details>
    </>,
  );
}
