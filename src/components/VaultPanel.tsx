import { useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { ShieldCheck, Trash2 } from "lucide-react";
import { errMsg } from "../hooks/resource";
import { useToast } from "../hooks/useToast";
import { projectsRes } from "../hooks/data";
import { GLOBAL_SCOPE, deleteSecret, setSecret } from "../hooks/secrets";
import { denialsRes, injectionsRes, vaultRes, type Injection } from "../hooks/vault";
import { formatDateTime } from "../format";

/** Coffre : tous les secrets (globaux et par projet), leur usage et les refus récents. Aucune valeur n'est affichée. */
function VaultPanel() {
  const { t, i18n } = useTranslation();
  const toast = useToast();
  const vault = vaultRes.use("all");
  const injections = injectionsRes.use("all");
  const denials = denialsRes.use("all");
  const projects = projectsRes.use("all").data ?? [];
  const [scope, setScope] = useState<number>(GLOBAL_SCOPE);
  const [name, setName] = useState<string>("");
  const [value, setValue] = useState<string>("");
  const [replacing, setReplacing] = useState<string | null>(null);
  const [newValue, setNewValue] = useState<string>("");
  const [busy, setBusy] = useState<boolean>(false);

  const date = (secs: number): string => formatDateTime(secs * 1000, i18n.language);
  const scopeLabel = (projectId: number, projectName: string | null): string =>
    projectId === GLOBAL_SCOPE ? t("vault.global") : (projectName ?? `#${projectId}`);
  const projectName = (id: number): string => projects.find((p) => p.id === id)?.name ?? `#${id}`;
  const who = (i: Injection): string =>
    [
      i.projectName ?? projectName(i.projectId),
      i.agentName ?? (i.agentId === null ? t("vault.terminal") : `#${i.agentId}`),
      i.cliId ?? t("vault.shell"),
    ].join(" · ");

  const run = async (job: () => Promise<void>, ok: string, failed: string): Promise<boolean> => {
    setBusy(true);
    try {
      await job();
      toast.success(ok);
      return true;
    } catch (e) {
      toast.error(`${failed} : ${errMsg(e)}`);
      return false;
    } finally {
      setBusy(false);
    }
  };

  const add = (e: FormEvent) => {
    e.preventDefault();
    const n = name.trim();
    void run(() => setSecret(scope, n, value), t("secrets.saved", { name: n }), t("secrets.saveFailed")).then((ok) => {
      if (ok) {
        setName("");
        setValue("");
      }
    });
  };

  const replace = (projectId: number, n: string) => {
    void run(() => setSecret(projectId, n, newValue), t("secrets.saved", { name: n }), t("secrets.saveFailed")).then((ok) => {
      if (ok) {
        setReplacing(null);
        setNewValue("");
      }
    });
  };

  const rowKey = (projectId: number, n: string): string => `${projectId}:${n}`;
  const secrets = vault.data ?? [];
  return (
    <div className="vault" data-testid="vault">
      <h3 className="settings-h with-icon" id="set-vault">
        <ShieldCheck size={14} aria-hidden="true" />
        {t("vault.title")}
      </h3>
      <p className="muted small">{t("vault.hint")}</p>
      {vault.error !== "" && <p role="alert" className="alert">{`${t("secrets.loadFailed")} : ${vault.error}`}</p>}
      {vault.data !== undefined && secrets.length === 0 && <p className="muted small">{t("secrets.empty")}</p>}
      {secrets.length > 0 && (
        <ul className="vault-list">
          {secrets.map((s) => {
            const key = rowKey(s.projectId, s.name);
            return (
              <li key={key} className="vault-row" data-testid="vault-row">
                <div className="secrets-row">
                  <span className="mono secrets-name">{s.name}</span>
                  <span className="badge">{scopeLabel(s.projectId, s.projectName)}</span>
                  <span className="muted small vault-grow">{t("vault.addedOn", { date: date(s.addedAt) })}</span>
                  {replacing === key ? (
                    <form
                      className="secrets-replace"
                      onSubmit={(e) => {
                        e.preventDefault();
                        replace(s.projectId, s.name);
                      }}
                    >
                      <input
                        type="password"
                        autoComplete="off"
                        autoFocus
                        value={newValue}
                        aria-label={t("secrets.newValue")}
                        placeholder={t("secrets.newValue")}
                        onChange={(e) => setNewValue(e.target.value)}
                      />
                      <button type="submit" className="btn btn--primary btn--sm" disabled={busy || newValue === ""}>
                        {t("secrets.save")}
                      </button>
                      <button
                        type="button"
                        className="btn btn--ghost btn--sm"
                        onClick={() => {
                          setReplacing(null);
                          setNewValue("");
                        }}
                      >
                        {t("secrets.cancel")}
                      </button>
                    </form>
                  ) : (
                    <>
                      <button
                        type="button"
                        className="btn btn--soft btn--sm"
                        aria-label={t("secrets.replaceFor", { name: s.name })}
                        onClick={() => {
                          setReplacing(key);
                          setNewValue("");
                        }}
                      >
                        {t("secrets.replace")}
                      </button>
                      <button
                        type="button"
                        className="icon-btn"
                        aria-label={t("secrets.delete", { name: s.name })}
                        title={t("secrets.delete", { name: s.name })}
                        disabled={busy}
                        onClick={() =>
                          void run(
                            () => deleteSecret(s.projectId, s.name),
                            t("secrets.deleted", { name: s.name }),
                            t("secrets.deleteFailed"),
                          )
                        }
                      >
                        <Trash2 size={13} aria-hidden="true" />
                      </button>
                    </>
                  )}
                </div>
                <p className="muted small vault-meta">
                  {s.allowedProjects.length === 0
                    ? t("vault.noProject")
                    : t("vault.allowedIn", { projects: s.allowedProjects.map((p) => p.name).join(", ") })}
                  {" — "}
                  {s.lastInjection === null
                    ? t("vault.neverInjected")
                    : t("vault.lastInjection", { date: date(s.lastInjection.at), who: who(s.lastInjection) })}
                </p>
              </li>
            );
          })}
        </ul>
      )}
      <form className="secrets-add" onSubmit={add}>
        <select value={scope} aria-label={t("vault.scope")} onChange={(e) => setScope(Number(e.target.value))}>
          <option value={GLOBAL_SCOPE}>{t("vault.global")}</option>
          {projects.map((p) => (
            <option key={p.id} value={p.id}>
              {p.name}
            </option>
          ))}
        </select>
        <input
          type="text"
          className="mono"
          autoComplete="off"
          spellCheck={false}
          value={name}
          aria-label={t("secrets.name")}
          placeholder="API_TOKEN"
          onChange={(e) => setName(e.target.value)}
        />
        <input
          type="password"
          autoComplete="off"
          value={value}
          aria-label={t("secrets.value")}
          placeholder={t("secrets.value")}
          onChange={(e) => setValue(e.target.value)}
        />
        <button type="submit" className="btn btn--primary btn--sm" disabled={busy || name.trim() === "" || value === ""}>
          {t("secrets.add")}
        </button>
      </form>
      {scope === GLOBAL_SCOPE && <p className="muted small">{t("vault.globalHint")}</p>}

      <h4 className="vault-sub">{t("vault.historyTitle")}</h4>
      {injections.data !== undefined && injections.data.length === 0 && <p className="muted small">{t("vault.historyEmpty")}</p>}
      {injections.data !== undefined && injections.data.length > 0 && (
        <ul className="vault-history" data-testid="vault-history">
          {injections.data.slice(0, 20).map((i, idx) => (
            <li key={`${i.at}-${i.name}-${idx}`} className="small">
              <span className="mono">{i.name}</span> <span className="muted">{`${date(i.at)} · ${who(i)}`}</span>
            </li>
          ))}
        </ul>
      )}

      <h4 className="vault-sub">{t("vault.denialsTitle")}</h4>
      {denials.data !== undefined && denials.data.length === 0 && <p className="muted small">{t("vault.denialsEmpty")}</p>}
      {denials.data !== undefined && denials.data.length > 0 && (
        <ul className="vault-history" data-testid="vault-denials">
          {denials.data.slice(0, 20).map((d) => (
            <li key={d.id} className="small">
              <span>{t(`vault.kind.${d.kind}`, { defaultValue: d.kind })}</span>{" "}
              <span className="mono">{d.detail}</span>{" "}
              <span className="muted">
                {`${date(d.at)} · ${projectName(d.projectId)}${d.cliId === null ? "" : ` · ${d.cliId}`}`}
              </span>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

export default VaultPanel;
