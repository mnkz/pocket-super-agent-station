import { useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { KeyRound, Trash2 } from "lucide-react";
import { errMsg } from "../hooks/resource";
import { useToast } from "../hooks/useToast";
import { GLOBAL_SCOPE, deleteSecret, secretsRes, setSecret } from "../hooks/secrets";

interface Props {
  /** Projet, ou `null` pour les secrets globaux. */
  projectId: number | null;
}

/** Coffre de secrets : ajouter, remplacer, supprimer. Une valeur n'est jamais réaffichée. */
function SecretsSection({ projectId }: Props) {
  const { t } = useTranslation();
  const toast = useToast();
  const scope = projectId ?? GLOBAL_SCOPE;
  const tag = projectId === null ? "global" : "project";
  const list = secretsRes.use(scope);
  const [name, setName] = useState<string>("");
  const [value, setValue] = useState<string>("");
  const [replacing, setReplacing] = useState<string | null>(null);
  const [newValue, setNewValue] = useState<string>("");
  const [busy, setBusy] = useState<boolean>(false);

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

  const replace = (n: string) => {
    void run(() => setSecret(scope, n, newValue), t("secrets.saved", { name: n }), t("secrets.saveFailed")).then((ok) => {
      if (ok) {
        setReplacing(null);
        setNewValue("");
      }
    });
  };

  const secrets = list.data ?? [];
  return (
    <div className="secrets" data-testid={`secrets-${tag}`}>
      <h3 className="usage-h with-icon">
        <KeyRound size={14} aria-hidden="true" />
        {t("secrets.title")}
      </h3>
      <p className="muted small">{t(projectId === null ? "secrets.hintGlobal" : "secrets.hintProject")}</p>
      {list.error !== "" && <p role="alert" className="alert">{`${t("secrets.loadFailed")} : ${list.error}`}</p>}
      {list.data !== undefined && secrets.length === 0 && <p className="muted small">{t("secrets.empty")}</p>}
      {secrets.length > 0 && (
        <ul className="secrets-list">
          {secrets.map((s) => (
            <li key={s.name} className="secrets-row" data-testid="secret-row">
              <span className="mono secrets-name">{s.name}</span>
              <span className="mono muted secrets-value" aria-hidden="true">
                {`••••••••${s.hint}`}
              </span>
              {replacing === s.name ? (
                <form
                  className="secrets-replace"
                  onSubmit={(e) => {
                    e.preventDefault();
                    replace(s.name);
                  }}
                >
                  <input
                    type="password"
                    autoComplete="off"
                    autoFocus
                    value={newValue}
                    aria-label={t("secrets.newValue")}
                    placeholder={t("secrets.newValue")}
                    data-testid="secret-new-value"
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
                    data-testid="secret-replace"
                    onClick={() => {
                      setReplacing(s.name);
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
                    data-testid="secret-delete"
                    onClick={() =>
                      void run(() => deleteSecret(scope, s.name), t("secrets.deleted", { name: s.name }), t("secrets.deleteFailed"))
                    }
                  >
                    <Trash2 size={13} aria-hidden="true" />
                  </button>
                </>
              )}
            </li>
          ))}
        </ul>
      )}
      <form className="secrets-add" onSubmit={add}>
        <input
          type="text"
          className="mono"
          autoComplete="off"
          spellCheck={false}
          value={name}
          aria-label={t("secrets.name")}
          placeholder="API_TOKEN"
          data-testid="secret-name"
          onChange={(e) => setName(e.target.value)}
        />
        <input
          type="password"
          autoComplete="off"
          value={value}
          aria-label={t("secrets.value")}
          placeholder={t("secrets.value")}
          data-testid="secret-value"
          onChange={(e) => setValue(e.target.value)}
        />
        <button
          type="submit"
          className="btn btn--primary btn--sm"
          disabled={busy || name.trim() === "" || value === ""}
          data-testid="secret-add"
        >
          {t("secrets.add")}
        </button>
      </form>
    </div>
  );
}

export default SecretsSection;
