import { useState } from "react";
import { ask } from "@tauri-apps/plugin-dialog";
import { useTranslation } from "react-i18next";
import { ChevronDown, ChevronRight, ShieldAlert, ShieldCheck, Shield } from "lucide-react";
import { agentsRes } from "../hooks/data";
import { launchPreview, shortArg, type LaunchPreview } from "../hooks/autonomy";
import { errMsg } from "../hooks/resource";
import { AUTONOMIES, stationRes, updateStation, type Autonomy } from "../hooks/station";
import { useToast } from "../hooks/useToast";

const ICONS = { cautious: ShieldCheck, balanced: Shield, autonomous: ShieldAlert } as const;

/** Badge du préréglage d'autonomie, affiché sur les cartes d'agent. */
export function AutonomyBadge({ autonomy }: { autonomy: Autonomy }) {
  const { t } = useTranslation();
  const Icon = ICONS[autonomy];
  return (
    <span
      className={`autonomy-badge autonomy-badge--${autonomy}`}
      title={t("autonomy.badgeHint", { level: t(`autonomy.levels.${autonomy}`) })}
      data-testid="autonomy-badge"
    >
      <Icon size={11} aria-hidden="true" />
      {t(`autonomy.levels.${autonomy}`)}
    </span>
  );
}

/** Sélecteur d'autonomie du projet et aperçu des drapeaux réels d'un agent. */
function AutonomyBar({ projectId }: { projectId: number }) {
  const { t } = useTranslation();
  const toast = useToast();
  const settings = stationRes.use(projectId).data;
  const agents = agentsRes.use(projectId).data ?? [];
  const [open, setOpen] = useState<boolean>(false);
  const [agentId, setAgentId] = useState<string>("");
  const [preview, setPreview] = useState<LaunchPreview | null>(null);
  const [previewErr, setPreviewErr] = useState<string>("");

  if (settings === undefined) return null;
  const current = settings.autonomy;
  const target = agents.find((a) => String(a.id) === agentId) ?? agents[0];

  const loadPreview = async (id: number | undefined) => {
    if (id === undefined) return;
    try {
      setPreview(await launchPreview(id));
      setPreviewErr("");
    } catch (e) {
      setPreview(null);
      setPreviewErr(errMsg(e));
    }
  };

  const choose = async (level: Autonomy) => {
    if (level === current) return;
    if (level === "autonomous") {
      const ok = await ask(t("autonomy.confirmBody"), {
        title: t("autonomy.confirmTitle"),
        kind: "warning",
        okLabel: t("autonomy.confirmOk"),
        cancelLabel: t("autonomy.confirmCancel"),
      });
      if (!ok) return;
    }
    try {
      await updateStation(projectId, { autonomy: level });
      if (open) await loadPreview(target?.id);
    } catch (e) {
      toast.error(`${t("autonomy.saveFailed")} : ${errMsg(e)}`);
    }
  };

  const toggle = () => {
    const next = !open;
    setOpen(next);
    if (next) void loadPreview(target?.id);
  };

  return (
    <div className="autonomy" data-testid="autonomy-bar">
      <div className="autonomy-row">
        <strong className="autonomy-label">{t("autonomy.title")}</strong>
        <div className="seg" role="group" aria-label={t("autonomy.title")}>
          {AUTONOMIES.map((l) => {
            const blocked = l === "autonomous" && !settings.isolation;
            return (
              <button
                key={l}
                type="button"
                aria-pressed={current === l}
                disabled={blocked}
                title={blocked ? t("autonomy.needsIsolation") : t(`autonomy.hints.${l}`)}
                className={`seg-btn${l === "autonomous" ? " seg-btn--danger" : ""}`}
                data-testid={`autonomy-${l}`}
                onClick={() => void choose(l)}
              >
                {t(`autonomy.levels.${l}`)}
              </button>
            );
          })}
        </div>
        <button type="button" className="btn btn--sm" aria-expanded={open} data-testid="autonomy-preview-toggle" onClick={toggle}>
          {open ? <ChevronDown size={14} aria-hidden="true" /> : <ChevronRight size={14} aria-hidden="true" />}
          {t("autonomy.preview")}
        </button>
      </div>
      {current === "autonomous" && (
        <p className="alert alert--warn small" role="note" data-testid="autonomy-warning">
          {t("autonomy.warning")}
        </p>
      )}
      {open && (
        <div className="autonomy-preview" data-testid="autonomy-preview">
          {agents.length === 0 ? (
            <p className="muted small">{t("autonomy.noAgent")}</p>
          ) : (
            <>
              <label className="small">
                {t("autonomy.previewAgent")}{" "}
                <select
                  value={String(target?.id ?? "")}
                  onChange={(e) => {
                    setAgentId(e.target.value);
                    void loadPreview(Number(e.target.value));
                  }}
                >
                  {agents.map((a) => (
                    <option key={a.id} value={a.id}>
                      {a.name}
                    </option>
                  ))}
                </select>
              </label>
              {previewErr !== "" ? (
                <p className="muted small">{previewErr}</p>
              ) : preview === null ? null : preview.args.length === 0 ? (
                <p className="muted small">{t("autonomy.noFlags")}</p>
              ) : (
                <code className="mono small autonomy-flags" data-testid="autonomy-flags">
                  {[preview.program ?? "", ...preview.args.map((a) => shortArg(a))].join(" ")}
                </code>
              )}
            </>
          )}
        </div>
      )}
    </div>
  );
}

export default AutonomyBar;
