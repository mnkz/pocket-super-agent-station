import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";

type AuthState = "connected" | "disconnected" | "unknown";

interface CliInfo {
  id: string;
  name: string;
  installed: boolean;
  path: string | null;
  version: string | null;
  auth: AuthState;
}

const AUTH_COLOR: Record<AuthState, string> = {
  connected: "#2e9e4f",
  disconnected: "#d64545",
  unknown: "#999999",
};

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
    <section>
      <h2>{t("clis.title")}</h2>
      <button type="button" disabled={loading} onClick={() => void refresh()}>
        {t("clis.refresh")}
      </button>
      {error !== "" && <p role="alert">{error}</p>}
      {loading && <p>{t("clis.loading")}</p>}
      <ul>
        {clis.map((c) => (
          <li key={c.id}>
            <span
              role="img"
              aria-label={t(`clis.auth.${c.auth}`)}
              title={t(`clis.auth.${c.auth}`)}
              style={{
                display: "inline-block",
                width: "0.7em",
                height: "0.7em",
                borderRadius: "50%",
                background: AUTH_COLOR[c.auth],
                marginRight: "0.5em",
              }}
            />
            <strong>{c.name}</strong>{" "}
            {c.installed ? (
              <small>
                {t("clis.installed")}
                {c.version !== null && ` · ${c.version}`} · {t(`clis.auth.${c.auth}`)}
              </small>
            ) : (
              <small>{t("clis.notInstalled")}</small>
            )}
          </li>
        ))}
      </ul>
    </section>
  );
}

export default Clis;
