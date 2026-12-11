import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { Loader2, X } from "lucide-react";

type FileStatus = "added" | "modified" | "deleted" | "renamed";

interface FileDiff {
  path: string;
  status: FileStatus;
  insertions: number;
  deletions: number;
  patch: string;
  truncated: boolean;
}

interface Props {
  agentId: number;
  agentName: string;
  refreshKey: number;
  onClose: () => void;
}

const STATUS_LETTER: Record<FileStatus, string> = {
  added: "A",
  modified: "M",
  deleted: "D",
  renamed: "R",
};

function lineClass(line: string): string {
  if (line.startsWith("@@")) return "dl dl--hunk";
  if (line.startsWith("+++") || line.startsWith("---")) return "dl dl--meta";
  if (line.startsWith("+")) return "dl dl--add";
  if (line.startsWith("-")) return "dl dl--del";
  return "dl";
}

function DiffView({ agentId, agentName, refreshKey, onClose }: Props) {
  const { t } = useTranslation();
  const [files, setFiles] = useState<FileDiff[] | null>(null);
  const [selected, setSelected] = useState<string | null>(null);
  const [error, setError] = useState<string>("");
  const inflight = useRef<boolean>(false);

  useEffect(() => {
    // Un rafraîchissement pendant un calcul lent est ignoré.
    if (inflight.current) return;
    inflight.current = true;
    invoke<FileDiff[]>("agent_diff", { agentId })
      .then((list) => {
        setFiles(list);
        setError("");
      })
      .catch((e: unknown) => setError(e instanceof Error ? e.message : String(e)))
      .finally(() => {
        inflight.current = false;
      });
  }, [agentId, refreshKey]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  const current = files?.find((f) => f.path === selected) ?? files?.[0] ?? null;

  return (
    <aside className="drawer" aria-label={t("diff.title", { name: agentName })} aria-busy={files === null && error === ""}>
      <header className="drawer-head">
        <h3>
          {t("diff.title", { name: agentName })}
        </h3>
        <button
          type="button"
          className="icon-btn"
          aria-label={t("diff.close")}
          title={t("diff.close")}
          onClick={onClose}
        >
          <X size={16} aria-hidden="true" />
        </button>
      </header>
      {error !== "" && <p role="alert" className="alert">{`${t("diff.loadFailed")} : ${error}`}</p>}
      {files === null && error === "" && (
        <p className="busy-note pad" role="status">
          <Loader2 size={13} className="spin" aria-hidden="true" /> {t("diff.loading")}
        </p>
      )}
      {files !== null && files.length === 0 && <p className="muted pad">{t("diff.empty")}</p>}
      {files !== null && files.length > 0 && (
        <div className="drawer-body">
          <ul aria-label={t("diff.files")} className="diff-files">
            {files.map((f) => (
              <li key={f.path}>
                <button
                  type="button"
                  className="diff-file"
                  aria-pressed={current?.path === f.path}
                  onClick={() => setSelected(f.path)}
                  title={`${t(`diff.status.${f.status}`)} · ${f.path}`}
                >
                  <span className={`fstatus fstatus--${f.status}`}>{STATUS_LETTER[f.status]}</span>
                  <span className="diff-path mono">{f.path}</span>
                  <span className="diff-counts mono">
                    <span className="add">+{f.insertions}</span> <span className="del">−{f.deletions}</span>
                  </span>
                </button>
              </li>
            ))}
          </ul>
          <div className="diff-patch">
            {current === null ? (
              <p className="muted pad">{t("diff.selectFile")}</p>
            ) : (
              <>
                {current.truncated && (
                  <p role="status" className="alert alert--warn">
                    {t("diff.truncated")}
                  </p>
                )}
                <pre className="patch mono">
                  {current.patch.split("\n").map((line, i) => (
                    <div key={i} className={lineClass(line)}>
                      {line === "" ? " " : line}
                    </div>
                  ))}
                </pre>
              </>
            )}
          </div>
        </div>
      )}
    </aside>
  );
}

export default DiffView;
