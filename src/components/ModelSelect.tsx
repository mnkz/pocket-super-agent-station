import { useState } from "react";
import { useTranslation } from "react-i18next";
import { modelCatalogRes } from "../hooks/profiles";

const OTHER = "__other__";
const DEFAULT = "";
const AUTO = "auto";

interface Props {
  cliId: string;
  value: string;
  disabled: boolean;
  onChange: (value: string) => void;
}

/** Menu déroulant des modèles d'une CLI, avec « auto », « Défaut » et « Autre… » (champ libre). */
function ModelSelect({ cliId, value, disabled, onChange }: Props) {
  const { t } = useTranslation();
  const catalog = modelCatalogRes.use("all").data?.[cliId] ?? [];
  const known = value === DEFAULT || value === AUTO || catalog.some((o) => o.id === value);
  const [other, setOther] = useState<boolean>(false);
  const free = other || !known;
  const custom = !known;
  return (
    <div className="model-select">
      <select
        aria-label={t("profiles.model")}
        value={free ? OTHER : value}
        disabled={disabled}
        onChange={(e) => {
          if (e.target.value === OTHER) {
            setOther(true);
          } else {
            setOther(false);
            onChange(e.target.value);
          }
        }}
      >
        <option value={DEFAULT}>{t("profiles.modelDefault")}</option>
        <option value={AUTO}>{t("profiles.modelAuto")}</option>
        {catalog.map((o) => (
          <option key={o.id} value={o.id}>
            {o.recommended ? `${o.label} ★` : o.label}
          </option>
        ))}
        <option value={OTHER}>{t("profiles.modelOther")}</option>
      </select>
      {free && (
        <>
          <input
            aria-label={t("profiles.modelOther")}
            value={value}
            placeholder={t("profiles.modelPlaceholder")}
            disabled={disabled}
            onChange={(e) => onChange(e.target.value)}
          />
          {custom && value.trim() !== "" && <span className="tag">{t("profiles.modelCustom")}</span>}
        </>
      )}
    </div>
  );
}

export default ModelSelect;
