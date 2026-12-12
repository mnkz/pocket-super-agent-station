import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { ask } from "@tauri-apps/plugin-dialog";
import { useTranslation } from "react-i18next";
import { formatBytes } from "../format";
import { createResource, errMsg } from "./resource";
import { useToast } from "./useToast";

export interface DiskItem {
  kind: string;
  path: string;
  bytes: number;
  projectId: number | null;
}

export interface ProjectDisk {
  projectId: number;
  name: string;
  stationBytes: number;
  worktreesBytes: number;
  projectBytes: number;
  totalBytes: number;
}

export interface DiskUsage {
  projects: ProjectDisk[];
  orphans: DiskItem[];
  orphanBytes: number;
  sharedBytes: number;
  appBytes: number;
  computedAt: number;
}

interface CleanupResult {
  freedBytes: number;
  removed: string[];
  errors: string[];
}

/** Clé « all » ou identifiant de projet ; le rechargement force le recalcul côté Rust. */
export const diskRes = createResource<string, DiskUsage>((key, force) =>
  invoke<DiskUsage>("disk_usage", { projectId: key === "all" ? null : Number(key), refresh: force }),
);

export const diskKey = (projectId: number | null): string => (projectId === null ? "all" : String(projectId));

/** Nettoyage en un clic : plan, confirmation (`ask`), suppression, toast. */
export function useCleanup(projectId: number | null): { busy: boolean; run: () => Promise<void> } {
  const { t, i18n } = useTranslation();
  const toast = useToast();
  const [busy, setBusy] = useState<boolean>(false);

  const run = async () => {
    setBusy(true);
    try {
      const plan = await invoke<DiskItem[]>("cleanup_plan", { projectId });
      const total = plan.reduce((sum, i) => sum + i.bytes, 0);
      if (plan.length === 0) {
        toast.info(t("disk.nothing"));
        return;
      }
      const ok = await ask(t("disk.confirm", { size: formatBytes(total, i18n.language), count: plan.length }), {
        title: t("disk.confirmTitle"),
        kind: "warning",
        okLabel: t("disk.clean"),
        cancelLabel: t("disk.cancel"),
      });
      if (!ok) return;
      const res = await invoke<CleanupResult>("cleanup_run", { paths: plan.map((i) => i.path) });
      toast.success(t("disk.freed", { size: formatBytes(res.freedBytes, i18n.language) }));
      if (res.errors.length > 0) toast.error(`${t("disk.partial")} : ${res.errors.join(" ; ")}`);
      await Promise.all([diskRes.reload("all"), projectId === null ? Promise.resolve() : diskRes.reload(diskKey(projectId))]);
    } catch (e) {
      toast.error(`${t("disk.cleanFailed")} : ${errMsg(e)}`);
    } finally {
      setBusy(false);
    }
  };

  return { busy, run };
}

export interface DedupGroup {
  size: number;
  hash: string;
  paths: string[];
  reclaimable: number;
}

export interface DedupReport {
  minBytes: number;
  filesScanned: number;
  groupCount: number;
  reclaimableBytes: number;
  top: DedupGroup[];
}

interface DedupApply {
  linked: number;
  freedBytes: number;
  skipped: number;
  errors: string[];
}

interface DedupUndo {
  restored: number;
  copiedBytes: number;
  errors: string[];
}

interface DedupJournal {
  links: number;
  bytes: number;
}

export interface DedupApi {
  busy: boolean;
  report: DedupReport | null;
  journal: DedupJournal;
  scan: () => Promise<void>;
  apply: () => Promise<void>;
  undo: () => Promise<void>;
}

/** Déduplication des caches de l'app par liens physiques (M13.1) : analyse, application, annulation. */
export function useDedup(): DedupApi {
  const { t, i18n } = useTranslation();
  const toast = useToast();
  const [busy, setBusy] = useState<boolean>(false);
  const [report, setReport] = useState<DedupReport | null>(null);
  const [journal, setJournal] = useState<DedupJournal>({ links: 0, bytes: 0 });
  const fmt = (n: number) => formatBytes(n, i18n.language);

  useEffect(() => {
    invoke<DedupJournal>("dedup_journal")
      .then(setJournal)
      .catch(() => undefined);
  }, []);

  const wrap = async (fn: () => Promise<void>): Promise<void> => {
    setBusy(true);
    try {
      await fn();
    } catch (e) {
      toast.error(`${t("dedup.failed")} : ${errMsg(e)}`);
    } finally {
      setBusy(false);
    }
  };

  const refreshJournal = async () => setJournal(await invoke<DedupJournal>("dedup_journal"));

  const scan = () =>
    wrap(async () => {
      setReport(await invoke<DedupReport>("dedup_scan", { minBytes: null }));
    });

  const apply = () =>
    wrap(async () => {
      const res = await invoke<DedupApply>("dedup_apply", { minBytes: null });
      toast.success(t("dedup.done", { size: fmt(res.freedBytes), count: res.linked }));
      if (res.errors.length > 0) toast.error(`${t("dedup.partial")} : ${res.errors.join(" ; ")}`);
      setReport(null);
      await refreshJournal();
      await diskRes.reload("all");
    });

  const undo = () =>
    wrap(async () => {
      const res = await invoke<DedupUndo>("dedup_undo");
      toast.success(t("dedup.undone", { size: fmt(res.copiedBytes), count: res.restored }));
      if (res.errors.length > 0) toast.error(`${t("dedup.partial")} : ${res.errors.join(" ; ")}`);
      setReport(null);
      await refreshJournal();
      await diskRes.reload("all");
    });

  return { busy, report, journal, scan, apply, undo };
}
