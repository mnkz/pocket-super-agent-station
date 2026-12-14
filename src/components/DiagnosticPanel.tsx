import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { ClipboardCopy, FileDown, FolderOpen, Loader2, Stethoscope } from "lucide-react";
import { fetchDiagnostic, saveDiagnostic } from "../hooks/diagnostic";
import { errMsg } from "../hooks/resource";
import { useToast } from "../hooks/useToast";

/** Réglages → Données et avancé : rapport de diagnostic (calculé et anonymisé côté Rust). */
function DiagnosticPanel() {
  const { t } = useTranslation();
  const toast = useToast();
  const [text, setText] = useState<string | null>(null);
  const [busy, setBusy] = useState<boolean>(false);

  const generate = async () => {
    setBusy(true);
    try {
      setText(await fetchDiagnostic(null, "all"));
    } catch (e) {
      toast.error(`${t("diagnostic.failed")} : ${errMsg(e)}`);
    } finally {
      setBusy(false);
    }
  };

  const copy = async () => {
    if (text === null) return;
    try {
      await navigator.clipboard.writeText(text);
      toast.success(t("diagnostic.copied"));
    } catch (e) {
      toast.error(`${t("diagnostic.failed")} : ${errMsg(e)}`);
    }
  };

  const saveAs = async () => {
    if (text === null) return;
    try {
      if (await saveDiagnostic(text, t("diagnostic.defaultName"), t("diagnostic.fileType"))) {
        toast.success(t("diagnostic.saved"));
      }
    } catch (e) {
      toast.error(`${t("diagnostic.saveFailed")} : ${errMsg(e)}`);
    }
  };

  const openLogs = () =>
    invoke<void>("open_logs_dir").catch((e: unknown) =>
      toast.error(`${t("diagnostic.openLogsFailed")} : ${errMsg(e)}`),
    );

  return (
    <div className="settings-block" aria-labelledby="set-diagnostic" data-testid="diagnostic-panel">
      <h3 id="set-diagnostic" className="settings-h with-icon">
        <Stethoscope size={14} aria-hidden="true" />
        {t("diagnostic.title")}
      </h3>
      <p className="muted small">{t("diagnostic.intro")}</p>
      <p className="small">{t("diagnostic.privacy")}</p>
      <div className="diag-actions">
        <button type="button" className="btn btn--soft" disabled={busy} aria-busy={busy} data-testid="diagnostic-generate" onClick={() => void generate()}>
          {busy ? <Loader2 size={14} className="spin" aria-hidden="true" /> : null} {busy ? t("diagnostic.generating") : t("diagnostic.generate")}
        </button>
        <button type="button" className="btn btn--soft" disabled={text === null} onClick={() => void copy()}>
          <ClipboardCopy size={14} aria-hidden="true" /> {t("diagnostic.copy")}
        </button>
        <button type="button" className="btn btn--soft" disabled={text === null} onClick={() => void saveAs()}>
          <FileDown size={14} aria-hidden="true" /> {t("diagnostic.save")}
        </button>
        <button type="button" className="btn btn--sm diag-logs" onClick={() => void openLogs()}>
          <FolderOpen size={14} aria-hidden="true" /> {t("diagnostic.openLogs")}
        </button>
      </div>
      {text !== null && (
        <pre className="diag-preview mono small" tabIndex={0} aria-label={t("diagnostic.preview")} data-testid="diagnostic-preview">
          {text}
        </pre>
      )}
    </div>
  );
}

export default DiagnosticPanel;
