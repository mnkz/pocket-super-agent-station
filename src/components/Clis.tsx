import { useState } from "react";
import { useTranslation } from "react-i18next";
import { RefreshCw } from "lucide-react";
import { clisRes } from "../hooks/data";
import { useToast } from "../hooks/useToast";
import { quotaRes } from "../hooks/usage";
import StatusDot from "./StatusDot";
import QuotaGauges from "./QuotaGauges";

interface Props {
  onOpenSettings: () => void;
}

function Clis({ onOpenSettings }: Props) {
  const { t } = useTranslation();
  const toast = useToast();
  const { data, loading, error } = clisRes.use("all");
  const [refreshing, setRefreshing] = useState<boolean>(false);
  const clis = data ?? [];
  const quotas = quotaRes.use("all").data;

  const refresh = async () => {
    setRefreshing(true);
    await clisRes.reload("all");
    setRefreshing(false);
    const { error: err } = clisRes.peek("all");
    if (err === "") toast.success(t("clis.refreshed"));
    else toast.error(`${t("clis.refreshFailed")} : ${err}`);
  };

  const busy = loading || refreshing;

  return (
    <section className="clis" aria-label={t("clis.title")} aria-busy={busy}>
      <div className="section-head">
        <h2 className="section-title">{t("clis.title")}</h2>
        <button
          type="button"
          className="icon-btn"
          disabled={busy}
          aria-label={refreshing ? t("clis.refreshing") : t("clis.refresh")}
          title={refreshing ? t("clis.refreshing") : t("clis.refresh")}
          onClick={() => void refresh()}
        >
          <RefreshCw size={14} className={busy ? "spin" : undefined} aria-hidden="true" />
        </button>
      </div>
      {data === undefined && error !== "" && (
        <p role="alert" className="alert">{`${t("clis.refreshFailed")} : ${error}`}</p>
      )}
      {data === undefined && loading && (
        <div className="skeleton-list" role="status" aria-label={t("clis.loading")}>
          <span className="skeleton skeleton-line" />
          <span className="skeleton skeleton-line" />
          <span className="skeleton skeleton-line" />
        </div>
      )}
      <ul className="cli-list">
        {clis.map((c) => {
          const detail = c.installed
            ? `${c.enabled ? "" : `${t("clis.disabled")} · `}${t("clis.installed")}${c.version !== null ? ` · ${c.version}` : ""} · ${t(`clis.auth.${c.auth}`)}`
            : t("clis.notInstalled");
          const quota = quotas?.find((q) => q.cliId === c.id && q.supported);
          return (
            <li key={c.id} className="cli-item">
              <div className={c.installed && c.enabled ? "cli" : "cli cli--off"} title={detail}>
              <StatusDot status={c.installed ? c.auth : "none"} label={t(`clis.auth.${c.auth}`)} />
              <span className="cli-name">{c.name}</span>
              <span className="cli-meta mono">{c.installed ? (c.version ?? "") : t("clis.notInstalled")}</span>
              <span className="sr-only">{detail}</span>
              </div>
              {quota !== undefined && quota.windows.length > 0 && <QuotaGauges cliName={c.name} quota={quota} />}
              {quota !== undefined && quota.windows.length === 0 && c.id === "claude" && c.installed && c.enabled && (
                <button type="button" className="link-btn small" onClick={onOpenSettings}>
                  {t("clis.quota.setBudget")}
                </button>
              )}
            </li>
          );
        })}
      </ul>
    </section>
  );
}

export default Clis;
