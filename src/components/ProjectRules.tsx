import { useState } from "react";
import { useTranslation } from "react-i18next";
import { ShieldCheck } from "lucide-react";
import { errMsg } from "../hooks/resource";
import { useToast } from "../hooks/useToast";
import { knownRule, RULE_LABELS } from "../hooks/chat";
import { rulesRes, saveRules, type AutonomyCeiling, type Rules } from "../hooks/vault";

interface Props {
  projectId: number;
}

const CEILINGS: AutonomyCeiling[] = ["cautious", "balanced", "autonomous"];

const toggle = (list: string[], item: string, on: boolean): string[] =>
  on ? (list.includes(item) ? list : [...list, item]) : list.filter((x) => x !== item);

/** Règles par projet : ce que les agents du projet ont le droit de faire (appliqué côté Rust au lancement). */
function ProjectRules({ projectId }: Props) {
  const { t } = useTranslation();
  const toast = useToast();
  const res = rulesRes.use(projectId);
  const [busy, setBusy] = useState<boolean>(false);
  const view = res.data;

  const save = async (next: Rules) => {
    setBusy(true);
    try {
      await saveRules(projectId, next);
    } catch (e) {
      toast.error(`${t("vault.rules.saveFailed")} : ${errMsg(e)}`);
    } finally {
      setBusy(false);
    }
  };

  if (view === undefined) {
    return res.error === "" ? null : <p role="alert" className="alert">{`${t("vault.rules.loadFailed")} : ${res.error}`}</p>;
  }
  const r = view.rules;
  const allClis = view.clis.map((c) => c.id);
  const cliOn = (id: string): boolean => r.allowedClis === null || r.allowedClis.includes(id);
  const setCli = (id: string, on: boolean) => {
    const cur = r.allowedClis ?? allClis;
    const next = toggle(cur, id, on);
    void save({ ...r, allowedClis: allClis.every((c) => next.includes(c)) ? null : next });
  };
  const mcpNames = view.mcpServers;
  const unsupportedWeb = view.clis.filter((c) => !c.webApplied).map((c) => c.name);
  const unsupportedMcp = view.clis.filter((c) => !c.mcpApplied).map((c) => c.name);

  return (
    <div className="project-rules" data-testid="project-rules">
      <h3 className="usage-h with-icon">
        <ShieldCheck size={14} aria-hidden="true" />
        {t("vault.rules.title")}
      </h3>
      <p className="muted small">{t("vault.rules.hint")}</p>

      <fieldset className="rules-group" disabled={busy}>
        <legend>{t("vault.rules.secrets")}</legend>
        {view.globals.length === 0 ? (
          <p className="muted small">{t("vault.rules.noGlobals")}</p>
        ) : (
          view.globals.map((n) => (
            <label key={n} className="rules-check">
              <input
                type="checkbox"
                checked={r.allowedSecrets.includes(n)}
                data-testid={`rule-secret-${n}`}
                onChange={(e) => void save({ ...r, allowedSecrets: toggle(r.allowedSecrets, n, e.target.checked) })}
              />
              <span className="mono">{n}</span>
            </label>
          ))
        )}
        <p className="muted small">{t("vault.rules.secretsHint")}</p>
      </fieldset>

      <fieldset className="rules-group" disabled={busy}>
        <legend>{t("vault.rules.clis")}</legend>
        {view.clis.map((c) => (
          <label key={c.id} className="rules-check">
            <input
              type="checkbox"
              checked={cliOn(c.id)}
              data-testid={`rule-cli-${c.id}`}
              onChange={(e) => setCli(c.id, e.target.checked)}
            />
            <span>{c.name}</span>
          </label>
        ))}
        <p className="muted small">{t("vault.rules.clisHint")}</p>
      </fieldset>

      <fieldset className="rules-group" disabled={busy}>
        <legend>{t("vault.rules.web")}</legend>
        <div className="seg" role="group" aria-label={t("vault.rules.web")}>
          {([true, false] as const).map((v) => (
            <button
              key={String(v)}
              type="button"
              aria-pressed={r.webTools === v}
              data-testid={`rule-web-${v ? "on" : "off"}`}
              onClick={() => void save({ ...r, webTools: v })}
            >
              {t(v ? "vault.rules.on" : "vault.rules.off")}
            </button>
          ))}
        </div>
        <p className="muted small">{t("vault.rules.webHint")}</p>
        {!r.webTools && unsupportedWeb.length > 0 && (
          <p className="muted small" data-testid="rule-web-unsupported">
            {t("vault.rules.notApplied", { clis: unsupportedWeb.join(", ") })}
          </p>
        )}
      </fieldset>

      <fieldset className="rules-group" disabled={busy}>
        <legend>{t("vault.rules.mcp")}</legend>
        <div className="seg" role="group" aria-label={t("vault.rules.mcp")}>
          {([false, true] as const).map((restricted) => (
            <button
              key={String(restricted)}
              type="button"
              aria-pressed={(r.allowedMcp !== null) === restricted}
              data-testid={`rule-mcp-${restricted ? "list" : "all"}`}
              onClick={() => void save({ ...r, allowedMcp: restricted ? [] : null })}
            >
              {t(restricted ? "vault.rules.mcpList" : "vault.rules.mcpAll")}
            </button>
          ))}
        </div>
        {r.allowedMcp !== null && (
          <>
            {mcpNames.length === 0 && <p className="muted small">{t("vault.rules.noMcp")}</p>}
            {mcpNames.map((n) => (
              <label key={n} className="rules-check">
                <input
                  type="checkbox"
                  checked={r.allowedMcp?.includes(n) === true}
                  onChange={(e) => void save({ ...r, allowedMcp: toggle(r.allowedMcp ?? [], n, e.target.checked) })}
                />
                <span className="mono">{n}</span>
              </label>
            ))}
            <p className="muted small">{t("vault.rules.mcpHint")}</p>
            {unsupportedMcp.length > 0 && (
              <p className="muted small">{t("vault.rules.notApplied", { clis: unsupportedMcp.join(", ") })}</p>
            )}
          </>
        )}
      </fieldset>

      <fieldset className="rules-group" disabled={busy}>
        <legend>{t("vault.rules.always")}</legend>
        {r.always.length === 0 ? (
          <p className="muted small">{t("vault.rules.alwaysNone")}</p>
        ) : (
          r.always.map((k) => (
            <div key={k} className="rules-check" data-testid={`rule-always-${k}`}>
              <span>{knownRule(k) ? t(RULE_LABELS[k]) : t("chat.ruleOther", { key: k })}</span>
              <span className="mono muted small">{k}</span>
              <button
                type="button"
                className="btn btn--sm btn--soft"
                onClick={() => void save({ ...r, always: r.always.filter((x) => x !== k) })}
              >
                {t("vault.rules.alwaysRevoke")}
              </button>
            </div>
          ))
        )}
        <p className="muted small">{t("vault.rules.alwaysHint")}</p>
      </fieldset>

      <fieldset className="rules-group" disabled={busy}>
        <legend>{t("vault.rules.autonomy")}</legend>
        <select
          value={r.maxAutonomy ?? "none"}
          aria-label={t("vault.rules.autonomy")}
          data-testid="rule-autonomy"
          onChange={(e) =>
            void save({
              ...r,
              maxAutonomy: CEILINGS.find((c) => c === e.target.value) ?? null,
            })
          }
        >
          <option value="none">{t("vault.rules.autonomyNone")}</option>
          {CEILINGS.map((c) => (
            <option key={c} value={c}>
              {t(`vault.rules.autonomy_${c}`)}
            </option>
          ))}
        </select>
        <p className="muted small">{t("vault.rules.autonomyHint")}</p>
      </fieldset>
    </div>
  );
}

export default ProjectRules;
