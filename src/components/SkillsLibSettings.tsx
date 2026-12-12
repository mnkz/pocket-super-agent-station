import { useState } from "react";
import { useTranslation } from "react-i18next";
import { KeyRound, Save, Trash2 } from "lucide-react";
import { errMsg } from "../hooks/resource";
import { useToast } from "../hooks/useToast";
import { libConfigRes, setLibConfig, setLibToken } from "../hooks/skills";

/** Réglages de la bibliothèque de skills en ligne : interrupteur (désactivé par défaut) et jeton GitHub facultatif. */
function SkillsLibSettings() {
  const { t } = useTranslation();
  const toast = useToast();
  const cfg = libConfigRes.use("all").data;
  const [token, setToken] = useState<string>("");
  const [busy, setBusy] = useState<boolean>(false);

  const run = async (fn: () => Promise<unknown>) => {
    setBusy(true);
    try {
      await fn();
    } catch (e) {
      toast.error(`${t("skillsLib.settings.failed")} : ${errMsg(e)}`);
    } finally {
      setBusy(false);
    }
  };

  if (cfg === undefined) return null;
  return (
    <div className="skills-settings" data-testid="skills-settings">
      <label className="bench-check">
        <input
          type="checkbox"
          checked={cfg.enabled}
          disabled={busy}
          data-testid="skills-lib-enabled"
          aria-label={t("skillsLib.settings.enabled")}
          onChange={(e) => void run(() => setLibConfig({ enabled: e.target.checked }))}
        />
        <span>{t("skillsLib.settings.enabled")}</span>
      </label>
      <p className="muted small" data-testid="skills-lib-privacy">
        {t("skillsLib.settings.privacy")}
      </p>
      <div className="skills-token">
        <label className="field field--inline">
          <span>
            <KeyRound size={14} aria-hidden="true" /> {t("skillsLib.settings.token")}
          </span>
          <input
            type="password"
            autoComplete="off"
            spellCheck={false}
            value={token}
            placeholder={cfg.hasToken ? t("skillsLib.settings.tokenSet") : t("skillsLib.settings.tokenPlaceholder")}
            data-testid="skills-token-input"
            onChange={(e) => setToken(e.target.value)}
          />
        </label>
        <button
          type="button"
          className="btn btn--soft btn--sm"
          disabled={busy || token.trim() === ""}
          data-testid="skills-token-save"
          onClick={() =>
            void run(async () => {
              await setLibToken(token.trim());
              setToken("");
              toast.success(t("skillsLib.settings.tokenSaved"));
            })
          }
        >
          <Save size={14} aria-hidden="true" /> {t("skillsLib.settings.save")}
        </button>
        {cfg.hasToken && (
          <button
            type="button"
            className="btn btn--ghost btn--sm"
            disabled={busy}
            data-testid="skills-token-remove"
            onClick={() => void run(() => setLibToken(null))}
          >
            <Trash2 size={14} aria-hidden="true" /> {t("skillsLib.settings.tokenRemove")}
          </button>
        )}
      </div>
      <p className="muted small">{t("skillsLib.settings.tokenHint")}</p>
    </div>
  );
}

export default SkillsLibSettings;
