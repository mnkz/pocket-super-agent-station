import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { RefreshCw } from "lucide-react";
import StatusDot from "./StatusDot";

type AuthState = "connected" | "disconnected" | "unknown";

interface CliInfo {
  id: string;
  name: string;
  installed: boolean;
  path: string | null;
  version: string | null;
  auth: AuthState;
}

function Clis() {
  const { t } = useTranslation();
  const [clis, setClis] = useState<CliInfo[]>([]);
  const [loading, setLoading] = useState<boolean>(true);
  const [error, setError] = useState<string>("");

  const refresh = useCallback(async () => {
    setLoading(true);
    setError("");
    try {
      setClis(await invoke<CliInfo[]>("detect_clis", { refresh: true }));
    } catch (e) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    invoke<CliInfo[]>("detect_clis", { refresh: false })
      .then(setClis)
      .catch((e: unknown) => setError(String(e)))
      .finally(() => setLoading(false));
  }, []);

  return (
    <section className="clis" aria-label={t("clis.title")}>
      <div className="section-head">
        <h2 className="section-title">{t("clis.title")}</h2>
        <button
          type="button"
          className="icon-btn"
          disabled={loading}
          aria-label={t("clis.refresh")}
          title={t("clis.refresh")}
          onClick={() => void refresh()}
        >
          <RefreshCw size={14} className={loading ? "spin" : undefined} aria-hidden="true" />
        </button>
      </div>
      {error !== "" && <p role="alert" className="alert">{error}</p>}
      {loading && clis.length === 0 && <p className="muted small">{t("clis.loading")}</p>}
      <ul className="cli-list">
        {clis.map((c) => {
          const detail = c.installed
            ? `${t("clis.installed")}${c.version !== null ? ` · ${c.version}` : ""} · ${t(`clis.auth.${c.auth}`)}`
            : t("clis.notInstalled");
          return (
            <li key={c.id} className={c.installed ? "cli" : "cli cli--off"} title={detail}>
              <StatusDot status={c.installed ? c.auth : "none"} label={t(`clis.auth.${c.auth}`)} />
              <span className="cli-name">{c.name}</span>
              <span className="cli-meta mono">{c.installed ? (c.version ?? "") : t("clis.notInstalled")}</span>
              <span className="sr-only">{detail}</span>
            </li>
          );
        })}
      </ul>
    </section>
  );
}

export default Clis;
