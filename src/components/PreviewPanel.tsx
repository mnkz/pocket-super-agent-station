import { useState } from "react";
import { openUrl } from "@tauri-apps/plugin-opener";
import { useTranslation } from "react-i18next";
import { ExternalLink, RotateCw, X } from "lucide-react";
import { errMsg } from "../hooks/resource";
import { useToast } from "../hooks/useToast";

export interface PreviewTarget {
  agentId: number;
  name: string;
  /** `null` : le serveur ne répond plus. */
  url: string | null;
}

interface PaneProps {
  target: PreviewTarget;
  onRemove: () => void;
}

function Pane({ target, onRemove }: PaneProps) {
  const { t } = useTranslation();
  const toast = useToast();
  const [reloads, setReloads] = useState<number>(0);
  const { url } = target;
  const external = () => {
    if (url === null) return;
    openUrl(url).catch((e: unknown) => toast.error(`${t("preview.openFailed")} : ${errMsg(e)}`));
  };
  return (
    <div className="preview-pane" data-testid="preview-pane" data-agent={target.agentId}>
      <div className="preview-bar">
        <strong className="preview-name">{target.name}</strong>
        <span className="mono small preview-url" title={url ?? ""} data-testid="preview-url">
          {url ?? "—"}
        </span>
        <button
          type="button"
          className="icon-btn"
          aria-label={t("preview.reload")}
          title={t("preview.reload")}
          disabled={url === null}
          data-testid="preview-reload"
          onClick={() => setReloads((n) => n + 1)}
        >
          <RotateCw size={14} aria-hidden="true" />
        </button>
        <button
          type="button"
          className="icon-btn"
          aria-label={t("preview.external")}
          title={t("preview.external")}
          disabled={url === null}
          data-testid="preview-external"
          onClick={external}
        >
          <ExternalLink size={14} aria-hidden="true" />
        </button>
        <button
          type="button"
          className="icon-btn"
          aria-label={t("preview.close")}
          title={t("preview.close")}
          data-testid="preview-close"
          onClick={onRemove}
        >
          <X size={14} aria-hidden="true" />
        </button>
      </div>
      {url === null ? (
        <p className="preview-stopped muted small">{t("preview.stopped")}</p>
      ) : (
        <iframe
          key={`${url}#${reloads}`}
          className="preview-frame"
          src={url}
          title={t("preview.frame", { name: target.name })}
          sandbox="allow-scripts allow-same-origin allow-forms allow-popups allow-modals"
        />
      )}
    </div>
  );
}

interface Props {
  targets: PreviewTarget[];
  /** Décalage à droite quand le diff est ouvert. */
  withDiff: boolean;
  onRemove: (agentId: number) => void;
}

/** Aperçu intégré : un serveur de dev, ou deux côte à côte pour comparer. */
function PreviewPanel({ targets, withDiff, onRemove }: Props) {
  const { t } = useTranslation();
  return (
    <aside
      className={`drawer drawer--preview${withDiff ? " drawer--with-diff" : ""}${targets.length > 1 ? " drawer--wide" : ""}`}
      aria-label={t("preview.panel")}
      data-testid="preview-panel"
    >
      {targets.map((tg) => (
        <Pane key={tg.agentId} target={tg} onRemove={() => onRemove(tg.agentId)} />
      ))}
    </aside>
  );
}

export default PreviewPanel;
