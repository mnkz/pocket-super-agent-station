import { useState } from "react";
import { useTranslation } from "react-i18next";
import { Loader2, LogOut, Play } from "lucide-react";
import { agentsRes, projectsRes } from "../hooks/data";
import { demoRes, stopDemo, type DemoAgentCost } from "../hooks/demo";
import { errMsg } from "../hooks/resource";
import { useToast } from "../hooks/useToast";
import { formatTokens, formatUsd } from "../format";
import CostShare from "./CostShare";

interface BarProps {
  /** La démo est quittée : retour à l'accueil. */
  onQuit: () => void;
}

/** Bandeau du mode démo : rappelle que tout est simulé et permet de quitter. */
export function DemoBar({ onQuit }: BarProps) {
  const { t } = useTranslation();
  const toast = useToast();
  const status = demoRes.use("all").data;
  const [busy, setBusy] = useState<boolean>(false);
  if (status === undefined || !status.active) return null;

  const quit = async () => {
    setBusy(true);
    try {
      await stopDemo();
      if (status.projectId !== null) agentsRes.set(status.projectId, []);
      await projectsRes.reload("all");
      await demoRes.reload("all");
      onQuit();
      toast.success(t("demo.stopped"));
    } catch (e) {
      toast.error(`${t("demo.stopFailed")} : ${errMsg(e)}`);
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="demo-bar" role="status" data-testid="demo-bar">
      <Play size={14} aria-hidden="true" />
      <span className="demo-bar-text">
        <strong>{t("demo.title")}</strong> {t("demo.hint")}
      </span>
      <button type="button" className="btn btn--sm" disabled={busy} onClick={() => void quit()} data-testid="demo-quit">
        {busy ? <Loader2 size={13} className="spin" aria-hidden="true" /> : <LogOut size={13} aria-hidden="true" />}{" "}
        {t("demo.quit")}
      </button>
    </div>
  );
}

/** Quota 5 h fictif de la démo : sert à afficher un pourcentage d'exemple. */
const DEMO_QUOTA_USD = 5;

/** Coût fictif d'un agent simulé, toujours étiqueté « démo ». */
export function DemoCostLine({ cost }: { cost: DemoAgentCost | undefined }) {
  const { t, i18n } = useTranslation();
  return (
    <div className="node-usage mono small" data-testid="demo-cost">
      <span>
        {cost === undefined
          ? t("demo.noCost")
          : t("usage.tokens", { count: cost.tokens, value: formatTokens(cost.tokens, i18n.language) })}
      </span>
      <span className="muted" title={cost === undefined ? undefined : t("share.demoHint", { usd: formatUsd(DEMO_QUOTA_USD, i18n.language) })}>
        {cost === undefined ? (
          ""
        ) : (
          <CostShare
            usd={cost.costUsd}
            share={{ percent: (cost.costUsd / DEMO_QUOTA_USD) * 100, basis: "5h", capacityUsd: DEMO_QUOTA_USD, estimated: false, calibratedAt: null }}
          />
        )}
      </span>
      <span className="tag tag--demo" title={t("demo.costHint")}>
        {t("demo.tag")}
      </span>
    </div>
  );
}
