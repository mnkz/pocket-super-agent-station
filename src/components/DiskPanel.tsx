import { useTranslation } from "react-i18next";
import { useEffect, useState } from "react";
import { Link2, Loader2, RefreshCw, Trash2, Undo2 } from "lucide-react";
import { diskKey, diskRes, useCleanup, useDedup } from "../hooks/disk";
import { formatBytes } from "../format";

interface Props {
  /** Projet affiché ; `null` pour tous (Paramètres). */
  projectId: number | null;
}

/** Tailles disque avec Rafraîchir et Nettoyer. Résumé d'un projet ou tableau de tous. */
function DiskPanel({ projectId }: Props) {
  const { t, i18n } = useTranslation();
  const disk = diskRes.use(diskKey(projectId));
  // Recalcul à l'ouverture : le cache en mémoire peut dater d'avant l'ajout des projets.
  const { reload } = disk;
  useEffect(() => {
    void reload();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [projectId]);
  const cleanup = useCleanup(projectId);
  const dedup = useDedup();
  const [confirming, setConfirming] = useState<boolean>(false);
  const lng = i18n.language;
  const fmt = (n: number) => formatBytes(n, lng);
  const d = disk.data;
  const rows = d?.projects ?? [];
  const report = dedup.report;
  const spin = <Loader2 size={14} className="spin" aria-hidden="true" />;
  const afterDedup = async (fn: () => Promise<void>) => {
    setConfirming(false);
    await fn();
    await disk.reload();
  };

  const dedupBlock = (
    <section className="dedup" aria-label={t("dedup.title")} data-testid="dedup">
      <h4>{t("dedup.title")}</h4>
      <p className="muted small">{t("dedup.hint")}</p>
      <div className="disk-actions">
        <button
          type="button"
          className="btn btn--soft"
          disabled={dedup.busy}
          aria-busy={dedup.busy}
          onClick={() => {
            setConfirming(false);
            void dedup.scan();
          }}
        >
          {dedup.busy ? spin : <Link2 size={14} aria-hidden="true" />} {t("dedup.scan")}
        </button>
        {dedup.journal.links > 0 && (
          <button type="button" className="btn btn--soft" disabled={dedup.busy} onClick={() => void afterDedup(dedup.undo)}>
            <Undo2 size={14} aria-hidden="true" /> {t("dedup.undo")}
          </button>
        )}
      </div>
      {dedup.journal.links > 0 && (
        <p className="muted small" data-testid="dedup-journal">
          {t("dedup.journal", { count: dedup.journal.links, size: fmt(dedup.journal.bytes) })}
        </p>
      )}
      {report !== null && (
        <div data-testid="dedup-report" role="status">
          {report.groupCount === 0 ? (
            <p className="small">{t("dedup.none", { count: report.filesScanned })}</p>
          ) : (
            <>
              <p className="small">
                {t("dedup.gain", { size: fmt(report.reclaimableBytes), groups: report.groupCount })}
              </p>
              <ul className="dedup-top mono small">
                {report.top.map((g) => (
                  <li key={g.hash}>
                    {fmt(g.reclaimable)} · {g.paths.length} × {fmt(g.size)} · {g.paths[0]}
                  </li>
                ))}
              </ul>
              {confirming ? (
                <div className="disk-actions" role="alertdialog" aria-label={t("dedup.confirmTitle")}>
                  <span className="small">{t("dedup.confirm", { size: fmt(report.reclaimableBytes) })}</span>
                  <button type="button" className="btn" disabled={dedup.busy} onClick={() => void afterDedup(dedup.apply)}>
                    {t("dedup.apply")}
                  </button>
                  <button type="button" className="btn btn--soft" onClick={() => setConfirming(false)}>
                    {t("disk.cancel")}
                  </button>
                </div>
              ) : (
                <button type="button" className="btn" disabled={dedup.busy} onClick={() => setConfirming(true)}>
                  {t("dedup.apply")}
                </button>
              )}
            </>
          )}
        </div>
      )}
    </section>
  );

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
      {dedupBlock}
    </div>
  );
}

export default DiskPanel;
