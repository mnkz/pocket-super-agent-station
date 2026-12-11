import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";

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

function lineColor(line: string): { color?: string; background?: string } {
  if (line.startsWith("@@")) return { color: "#0b6bcb", background: "#e8f1fb" };
  if (line.startsWith("+++") || line.startsWith("---")) return { color: "#666666" };
  if (line.startsWith("+")) return { background: "#e6f6ea", color: "#1a6b32" };
  if (line.startsWith("-")) return { background: "#fdecec", color: "#a12a2a" };
  return {};
}

function DiffView({ agentId, agentName, refreshKey, onClose }: Props) {
  const { t } = useTranslation();
  const [files, setFiles] = useState<FileDiff[] | null>(null);
  const [selected, setSelected] = useState<string | null>(null);
  const [error, setError] = useState<string>("");

  useEffect(() => {
    let disposed = false;
    invoke<FileDiff[]>("agent_diff", { agentId })
      .then((list) => {
        if (!disposed) {
          setFiles(list);
          setError("");
        }
      })
      .catch((e: unknown) => {
        if (!disposed) setError(String(e));
      });
    return () => {
      disposed = true;
    };
  }, [agentId, refreshKey]);

  const current = files?.find((f) => f.path === selected) ?? files?.[0] ?? null;

  return (
    <section aria-label={t("diff.title", { name: agentName })}>
      <h3>
        {t("diff.title", { name: agentName })}{" "}
        <button type="button" onClick={onClose}>
          {t("diff.close")}
        </button>
      </h3>
      {error !== "" && <p role="alert">{error}</p>}
      {files === null && error === "" && <p>{t("diff.loading")}</p>}
      {files !== null && files.length === 0 && <p>{t("diff.empty")}</p>}
      {files !== null && files.length > 0 && (
        <div style={{ display: "flex", gap: "1em", alignItems: "flex-start" }}>
          <ul aria-label={t("diff.files")} style={{ listStyle: "none", padding: 0, minWidth: "16em" }}>
            {files.map((f) => (
              <li key={f.path}>
                <button
                  type="button"
                  aria-pressed={current?.path === f.path}
                  onClick={() => setSelected(f.path)}
                  title={t(`diff.status.${f.status}`)}
                  style={{ width: "100%", textAlign: "left" }}
                >
                  <code>{STATUS_LETTER[f.status]}</code> {f.path}{" "}
                  <small>
                    <span style={{ color: "#1a6b32" }}>+{f.insertions}</span>{" "}
                    <span style={{ color: "#a12a2a" }}>−{f.deletions}</span>
                  </small>
                </button>
              </li>
            ))}
          </ul>
          <div style={{ flex: 1, minWidth: 0 }}>
            {current === null ? (
              <p>{t("diff.selectFile")}</p>
            ) : (
              <>
                {current.truncated && <p role="status">{t("diff.truncated")}</p>}
                <pre
                  style={{
                    fontFamily: "ui-monospace, Consolas, monospace",
                    fontSize: "0.85em",
                    overflow: "auto",
                    maxHeight: "60vh",
                    margin: 0,
                  }}
                >
                  {current.patch.split("\n").map((line, i) => (
                    <div key={i} style={lineColor(line)}>
                      {line === "" ? " " : line}
                    </div>
                  ))}
                </pre>
              </>
            )}
          </div>
        </div>
      )}
    </section>
  );
}

export default DiffView;
