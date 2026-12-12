import { useState } from "react";
import { useTranslation } from "react-i18next";
import { Columns3 } from "lucide-react";
import CliCompare from "./CliCompare";
import type { CliRange } from "../hooks/usage";

/** Vue « Toutes les CLI » (depuis le tableau de bord). */
function CliView() {
  const { t } = useTranslation();
  const [range, setRange] = useState<CliRange>("7d");
  return (
    <section className="dash" aria-label={t("usage.cli.title")}>
      <header className="dash-head">
        <h2 className="dash-title with-icon">
          <Columns3 size={18} aria-hidden="true" />
          {t("usage.cli.title")}
        </h2>
      </header>
      <div className="dash-card">
        <CliCompare range={range} onRange={setRange} />
      </div>
    </section>
  );
}

export default CliView;
