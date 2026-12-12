import { useState } from "react";
import { open as pickDir } from "@tauri-apps/plugin-dialog";
import { useTranslation } from "react-i18next";
import { ChevronDown, ChevronRight, FolderSearch, ScanSearch } from "lucide-react";
import { auditFolder, auditRes, type AuditItem } from "../hooks/audit";
import { errMsg } from "../hooks/resource";
import { useToast } from "../hooks/useToast";

function Row({ item }: { item: AuditItem }) {
  const { t } = useTranslation();
  return (
    <li className="audit-item" data-testid={`audit-${item.kind}-${item.name}`} data-risk={item.risk}>
      <div className="audit-item-head">
        <span className={`risk risk--${item.risk}`} data-testid="audit-risk">
          {t(`audit.risk.${item.risk}`)}
        </span>
        <strong className="audit-name">{item.name}</strong>
        <span className="muted small">{t(`audit.source.${item.source}` as "audit.source.global")}</span>
      </div>
      {item.command !== null && <code className="mono small audit-cmd">{item.command}</code>}
      <ul className="audit-reasons small">
        {item.reasons.map((r) => (
          <li key={r.code} className={`audit-reason audit-reason--${r.level}`}>
            {t(`audit.reasons.${r.code}` as "audit.reasons.none")}
            {r.detail !== "" && <span className="muted mono"> · {r.detail}</span>}
          </li>
        ))}
      </ul>
    </li>
  );
}

function Group({ title, items, empty }: { title: string; items: AuditItem[]; empty: string }) {
  return (
    <div className="audit-group">
      <h3 className="audit-sub">{title}</h3>
      {items.length === 0 ? (
        <p className="muted small">{empty}</p>
      ) : (
        <ul className="audit-list">
          {items.map((i) => (
            <Row key={`${i.source}:${i.name}`} item={i} />
          ))}
        </ul>
      )}
    </div>
  );
}

/** Audit statique (sans exécution) des skills et des serveurs MCP visibles. */
function AuditPanel({ projectId }: { projectId: number }) {
  const { t } = useTranslation();
  const toast = useToast();
  const [open, setOpen] = useState<boolean>(false);
  const [folder, setFolder] = useState<AuditItem | null>(null);
  const report = auditRes.use(open ? String(projectId) : null);

  const pick = async () => {
    try {
      const dir = await pickDir({ directory: true, multiple: false, title: t("audit.pickTitle") });
      if (typeof dir !== "string") return;
      setFolder(await auditFolder(dir));
    } catch (e) {
      toast.error(`${t("audit.failed")} : ${errMsg(e)}`);
    }
  };

  return (
    <section className="usage audit" aria-label={t("audit.title")}>
      <div className="usage-head">
        <button
          type="button"
          className="usage-toggle"
          aria-expanded={open}
          aria-controls="audit-body"
          title={t("audit.toggle")}
          onClick={() => setOpen((o) => !o)}
        >
          {open ? <ChevronDown size={14} aria-hidden="true" /> : <ChevronRight size={14} aria-hidden="true" />}
          <ScanSearch size={16} aria-hidden="true" />
          <h2 className="usage-title">{t("audit.title")}</h2>
        </button>
      </div>
      {open && (
        <div id="audit-body" className="audit-body" data-testid="audit-body">
          <p className="muted small">{t("audit.intro")}</p>
          <div className="audit-actions">
            <button type="button" className="btn btn--sm" data-testid="audit-pick" onClick={() => void pick()}>
              <FolderSearch size={14} aria-hidden="true" /> {t("audit.pick")}
            </button>
            <button type="button" className="btn btn--sm" onClick={() => void report.reload()}>
              {t("audit.rescan")}
            </button>
          </div>
          {folder !== null && (
            <div className="audit-folder" data-testid="audit-folder">
              <h3 className="audit-sub">{t("audit.folderResult")}</h3>
              <ul className="audit-list">
                <Row item={folder} />
              </ul>
            </div>
          )}
          {report.error !== "" && <p role="alert" className="alert">{`${t("audit.failed")} : ${report.error}`}</p>}
          {report.data === undefined ? (
            report.loading && <p className="muted small">{t("audit.loading")}</p>
          ) : (
            <>
              <Group title={t("audit.skills")} items={report.data.skills} empty={t("audit.noSkills")} />
              <Group title={t("audit.mcp")} items={report.data.mcp} empty={t("audit.noMcp")} />
            </>
          )}
        </div>
      )}
    </section>
  );
}

export default AuditPanel;
