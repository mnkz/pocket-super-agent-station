import { useTranslation } from "react-i18next";
import { Loader2, RefreshCw, Trash2 } from "lucide-react";
import { diskKey, diskRes, useCleanup } from "../hooks/disk";
import { formatBytes } from "../format";

interface Props {
  /** Projet affiché ; `null` pour tous (Paramètres). */
  projectId: number | null;
}

/** Tailles disque avec Rafraîchir et Nettoyer. Résumé d'un projet ou tableau de tous. */
function DiskPanel({ projectId }: Props) {
  const { t, i18n } = useTranslation();
  const disk = diskRes.use(diskKey(projectId));
  const cleanup = useCleanup(projectId);
  const lng = i18n.language;
  const fmt = (n: number) => formatBytes(n, lng);
  const d = disk.data;
  const rows = d?.projects ?? [];

  const actions = (
    <div className="disk-actions">
      <button
        type="button"
        className="btn btn--soft"
        disabled={disk.loading || cleanup.busy}
        aria-busy={disk.loading}
        onClick={() => void disk.reload()}
      >
        {disk.loading ? <Loader2 size={14} className="spin" aria-hidden="true" /> : <RefreshCw size={14} aria-hidden="true" />}{" "}
        {t("disk.refresh")}
      </button>
      <button
        type="button"
        className="btn btn--soft"
        disabled={cleanup.busy || disk.loading}
        aria-busy={cleanup.busy}
        onClick={() => void cleanup.run()}
      >
        {cleanup.busy ? <Loader2 size={14} className="spin" aria-hidden="true" /> : <Trash2 size={14} aria-hidden="true" />}{" "}
        {t("disk.clean")}
      </button>
    </div>
  );

  return (
    <div className="disk" aria-busy={disk.loading}>
      {d === undefined && disk.loading && (
        <div className="skeleton-list" role="status" aria-label={t("disk.loading")}>
          <span className="skeleton skeleton-line" />
          <span className="skeleton skeleton-line" />
        </div>
      )}
      {d === undefined && !disk.loading && disk.error !== "" && (
        <p role="alert" className="alert">{`${t("disk.loadFailed")} : ${disk.error}`}</p>
      )}
      {d !== undefined && projectId !== null && rows[0] !== undefined && (
        <dl className="disk-summary" data-testid="disk-summary">
          <div>
            <dt>{t("disk.station")}</dt>
            <dd className="mono">{fmt(rows[0].stationBytes)}</dd>
          </div>
          <div>
            <dt>{t("disk.worktrees")}</dt>
            <dd className="mono">{fmt(rows[0].worktreesBytes)}</dd>
          </div>
          <div>
            <dt>{t("disk.projectDir")}</dt>
            <dd className="mono">{fmt(rows[0].projectBytes)}</dd>
          </div>
        </dl>
      )}
      {d !== undefined && projectId === null && (
        <>
          {rows.length === 0 ? (
            <p className="muted small">{t("disk.noProjects")}</p>
          ) : (
            <table className="disk-table" data-testid="disk-table">
              <thead>
                <tr>
                  <th scope="col">{t("disk.project")}</th>
                  <th scope="col">{t("disk.station")}</th>
                  <th scope="col">{t("disk.worktrees")}</th>
                  <th scope="col">{t("disk.projectDir")}</th>
                  <th scope="col">{t("disk.total")}</th>
                </tr>
              </thead>
              <tbody>
                {rows.map((r) => (
                  <tr key={r.projectId}>
                    <th scope="row">{r.name}</th>
                    <td className="mono">{fmt(r.stationBytes)}</td>
                    <td className="mono">{fmt(r.worktreesBytes)}</td>
                    <td className="mono">{fmt(r.projectBytes)}</td>
                    <td className="mono">{fmt(r.totalBytes)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
          <dl className="disk-summary">
            <div>
              <dt>{t("disk.shared")}</dt>
              <dd className="mono">{fmt(d.sharedBytes)}</dd>
            </div>
            <div>
              <dt>{t("disk.orphans", { count: d.orphans.length })}</dt>
              <dd className="mono">{fmt(d.orphanBytes)}</dd>
            </div>
            <div>
              <dt>{t("disk.appTotal")}</dt>
              <dd className="mono">{fmt(d.appBytes)}</dd>
            </div>
          </dl>
        </>
      )}
      {actions}
    </div>
  );
}

export default DiskPanel;
