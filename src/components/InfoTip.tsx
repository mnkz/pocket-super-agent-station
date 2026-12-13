import { useId, useState, type ReactNode } from "react";
import { Info } from "lucide-react";
import { useTranslation } from "react-i18next";

interface Props {
  /** Nom accessible du bouton ; « Plus d'infos » par défaut. */
  label?: string;
  testId?: string;
  children: ReactNode;
}

/** Bouton ⓘ accessible : l'infobulle s'ouvre au survol, au focus et au clic, Échap la ferme. */
function InfoTip({ label, testId, children }: Props) {
  const { t } = useTranslation();
  const [open, setOpen] = useState<boolean>(false);
  const tipId = useId();
  return (
    <span className="infotip">
      <button
        type="button"
        className="btn btn--ghost btn--sm packs-info"
        data-testid={testId}
        aria-label={label ?? t("infotip.open")}
        aria-expanded={open}
        aria-describedby={tipId}
        onClick={() => setOpen((v) => !v)}
        onFocus={() => setOpen(true)}
        onBlur={() => setOpen(false)}
        onMouseEnter={() => setOpen(true)}
        onMouseLeave={() => setOpen(false)}
        onKeyDown={(e) => {
          if (e.key === "Escape") setOpen(false);
        }}
      >
        <Info size={14} aria-hidden="true" />
      </button>
      <div id={tipId} role="tooltip" className="packs-tip small infotip-pop" hidden={!open}>
        {children}
      </div>
    </span>
  );
}

export default InfoTip;
