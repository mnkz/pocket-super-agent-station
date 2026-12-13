import { useState } from "react";
import InfoTip from "./InfoTip";
import { useTranslation } from "react-i18next";
import { Loader2 } from "lucide-react";
import { clisRes, settingsRes, updateSettings } from "../hooks/data";
import { errMsg } from "../hooks/resource";
import { TIERS, routingInfoRes, type Tier } from "../hooks/routing";
import { useToast } from "../hooks/useToast";
import { TIER_ICONS } from "./TierBadge";

interface CellProps {
  cli: string;
  tier: Tier;
  value: string;
  suggestions: string[];
}

/** Une case de la table : enregistrée à la sortie du champ. */
function Cell({ cli, tier, value, suggestions }: CellProps) {
  const { t } = useTranslation();
  const toast = useToast();
  const [draft, setDraft] = useState<string>(value);
  const [shown, setShown] = useState<string>(value);
  const [saving, setSaving] = useState<boolean>(false);
  if (shown !== value) {
    setShown(value);
    setDraft(value);
  }
  const listId = `routing-${cli}`;
  const commit = async () => {
    const next = draft.trim();
    if (next === value) {
      setDraft(value);
      return;
    }
    setSaving(true);
    try {
      await updateSettings({ routing: { [cli]: { [tier]: next } } });
    } catch (e) {
      toast.error(`${t("routing.saveFailed")} : ${errMsg(e)}`);
      setDraft(value);
    } finally {
      setSaving(false);
    }
  };
  return (
    <>
      <input
        className="routing-input mono"
        value={draft}
        list={listId}
        disabled={saving}
        placeholder={t("routing.cliDefault")}
        aria-label={t("routing.cellLabel", { cli, tier: t(`routing.tier.${tier}`) })}
        onChange={(e) => setDraft(e.target.value)}
        onBlur={() => void commit()}
        onKeyDown={(e) => {
          if (e.key === "Enter") e.currentTarget.blur();
        }}
      />
      {saving && <Loader2 size={12} className="spin" aria-hidden="true" />}
      <datalist id={listId}>
        {suggestions.map((s) => (
          <option key={s} value={s} />
        ))}
      </datalist>
    </>
  );
}

/** Table niveau × CLI du routage des modèles et mots-clés du classifieur. */
function RoutingPanel() {
  const { t } = useTranslation();
  const settings = settingsRes.use("all");
  const clis = clisRes.use("all");
  const info = routingInfoRes.use("all");
  const table = settings.data?.routing;
  const ids = Object.keys(table ?? {});
  const baseName = (id: string): string => clis.data?.find((c) => c.id === id)?.name ?? id;
  const name = (id: string): string =>
    id.endsWith(":effort") ? t("routing.effortRow", { name: baseName(id.slice(0, -7)) }) : baseName(id);

  return (
    <div className="routing">
      <p className="muted small">
        {t("routing.hint")} <InfoTip>{t("infotip.routing")}</InfoTip>
      </p>
      {table === undefined ? (
        <span className="skeleton skeleton-line" />
      ) : (
        <div className="bench-scroll">
          <table className="disk-table routing-table" data-testid="routing-table">
            <thead>
              <tr>
                <th scope="col">{t("routing.level")}</th>
                {ids.map((id) => (
                  <th key={id} scope="col">
                    {name(id)}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {TIERS.map((tier) => {
                const Icon = TIER_ICONS[tier];
                return (
                  <tr key={tier}>
                    <th scope="row">
                      <span className="with-icon">
                        <Icon size={13} aria-hidden="true" /> {t(`routing.tier.${tier}`)}
                      </span>
                    </th>
                    {ids.map((id) => (
                      <td key={id}>
                        <Cell cli={id} tier={tier} value={table[id]?.[tier] ?? ""} suggestions={info.data?.suggestions[id] ?? []} />
                      </td>
                    ))}
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
      )}
      <p className="muted small">{t("routing.noDefault")}</p>
      {ids.some((id) => id.endsWith(":effort")) && <p className="muted small">{t("routing.effortHint")}</p>}
      {info.data !== undefined && (
        <div className="routing-words">
          <div>
            <strong className="small">{t("routing.lightWords")}</strong>
            <p className="mono small muted" data-testid="routing-light">
              {info.data.light.join(" · ")}
            </p>
          </div>
          <div>
            <strong className="small">{t("routing.heavyWords")}</strong>
            <p className="mono small muted" data-testid="routing-heavy">
              {info.data.heavy.join(" · ")}
            </p>
          </div>
          <p className="muted small">{t("routing.wordsHint")}</p>
        </div>
      )}
    </div>
  );
}

export default RoutingPanel;
