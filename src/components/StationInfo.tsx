import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { Pencil } from "lucide-react";
import { stationGet, type StationRow } from "../hooks/station";
import { emitIntent } from "../hooks/intents";
import { useNav } from "../hooks/nav";
import { errMsg } from "../hooks/resource";

/** Valeur lue dans le TOML figé d'une station (`cli = "x"`), `null` si absente. */
function tomlString(toml: string, key: string): string | null {
  const m = new RegExp(`^${key}\\s*=\\s*"([^"]*)"`, "m").exec(toml);
  return m ? m[1] : null;
}

/** Infos de la station ouverte (preset, CLI, budget) ; la modification passe par la modale d'édition existante. */
function StationInfo({ stationId }: { stationId: number | null }) {
  const { t } = useTranslation();
  const { state } = useNav();
  const [row, setRow] = useState<StationRow | null>(null);
  const [error, setError] = useState("");
  const projectId = state.projectId;

  useEffect(() => {
    if (stationId === null) return;
    let live = true;
    stationGet(stationId)
      .then((r) => live && setRow(r))
      .catch((e: unknown) => live && setError(errMsg(e)));
    return () => {
      live = false;
    };
  }, [stationId]);

  if (stationId === null || projectId === null) return null;
  return (
    <section className="station-info" data-testid="station-info" aria-label={t("stationSpace.info")}>
      <h2 className="small">{t("stationSpace.info")}</h2>
      {error !== "" && <p role="alert" className="small">{error}</p>}
      {row !== null && (
        <dl className="small">
          <dt>{t("newStation.preset")}</dt>
          <dd className="mono">{row.presetId}</dd>
          <dt>{t("newStation.cli")}</dt>
          <dd className="mono">{tomlString(row.presetToml, "cli") ?? t("newStation.cliDefault")}</dd>
          <dt>{t("newStation.budget")}</dt>
          <dd className="mono">{row.budgetUsd === null ? t("newStation.budgetPlaceholder") : `${row.budgetUsd} $`}</dd>
        </dl>
      )}
      <button
        type="button"
        className="btn btn--soft btn--sm"
        data-testid="station-edit"
        onClick={() => emitIntent({ kind: "newStation", projectId, stationId })}
      >
        <Pencil size={13} aria-hidden="true" /> {t("sidebarStations.edit")}
      </button>
    </section>
  );
}

export default StationInfo;
