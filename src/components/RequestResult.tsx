import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { CheckCircle2 } from "lucide-react";
import { chatRes, orchestratorRes, type ChatMessage } from "../hooks/chat";
import { closeRequest, closeSummary } from "../hooks/closeRequest";
import { errMsg } from "../hooks/resource";
import { useToast } from "../hooks/useToast";

/** Dernier échange de la demande en cours : c'est lui qui porte le bilan final de l'orchestrateur. */
export function finalMessage(messages: ChatMessage[]): ChatMessage | undefined {
  const sinceSep = messages.slice(messages.map((x) => x.kind).lastIndexOf("separator") + 1);
  const talk = sinceSep.filter((x) => x.role === "user" || x.role === "orchestrator");
  const last = talk[talk.length - 1];
  return last?.role === "orchestrator" && !last.meta?.from && last.meta?.final === true ? last : undefined;
}

/** Carte Résultat : visible quand la demande est finie ; fusion et clôture passent par les commandes existantes. */
function RequestResult({ projectId }: { projectId: number }) {
  const { t } = useTranslation();
  const toast = useToast();
  const final = finalMessage(chatRes.use(projectId).data ?? []);
  const workersRunning = orchestratorRes.use(projectId).data?.workersRunning ?? 0;
  const [busy, setBusy] = useState(false);
  const [confirmClose, setConfirmClose] = useState(false);
  const [note, setNote] = useState<string | null>(null);

  if (final === undefined) return null;

  const run = async (fn: () => Promise<void>, failed: string) => {
    setBusy(true);
    try {
      await fn();
    } catch (e) {
      toast.error(`${failed} : ${errMsg(e)}`);
    } finally {
      setBusy(false);
    }
  };

  const close = () => {
    setConfirmClose(false);
    return run(async () => setNote(closeSummary(t, await closeRequest(projectId))), t("chat.requestDone.closeFailed"));
  };

  // La fusion est faite par l'orchestrateur : on lui demande par le chat, comme l'utilisateur le ferait.
  const merge = () =>
    run(async () => {
      await invoke("send_chat", { projectId, text: t("chat.requestDone.mergeMessage"), images: [] });
      await Promise.all([chatRes.reload(projectId), orchestratorRes.reload(projectId)]);
    }, t("chat.requestDone.mergeFailed"));

  // Choix proposés par le bilan : même chemin que la réponse à une question `ask`.
  const answer = (value: string, always: boolean) =>
    run(async () => {
      await invoke<ChatMessage>("answer_ask", {
        projectId: final.projectId,
        agentId: final.agentId,
        text: value,
        messageId: final.id,
        always,
      });
    }, t("chat.answerFailed"));
  const answerable = final.agentId !== null;

  return (
    <section className="chat-done request-result" aria-label={t("chat.requestDone.title")} data-testid="request-result">
      <span className="chat-done-title">
        <CheckCircle2 size={14} aria-hidden="true" /> {t("chat.requestDone.title")}
      </span>
      {confirmClose ? (
        <span className="chat-done-actions">
          <span>{t("chat.closeRequest.confirm")}</span>
          <button type="button" className="btn btn--soft btn--sm" disabled={busy} onClick={() => void close()}>
            {t("chat.newRequest.yes")}
          </button>
          <button type="button" className="btn btn--soft btn--sm" disabled={busy} onClick={() => setConfirmClose(false)}>
            {t("chat.newRequest.cancel")}
          </button>
        </span>
      ) : (
        <span className="chat-done-actions">
          {answerable &&
            (final.meta?.options ?? []).map((o) => (
              <button key={o} type="button" className="btn btn--soft btn--sm" disabled={busy} onClick={() => void answer(o, false)}>
                {o}
              </button>
            ))}
          {answerable && final.meta?.key !== undefined && (
            <button type="button" className="btn btn--soft btn--sm" disabled={busy} onClick={() => void answer("oui", true)}>
              {t("chat.alwaysYes")}
            </button>
          )}
          <button
            type="button"
            className="btn btn--primary btn--sm"
            data-tip={t("chat.requestDone.mergeTip")}
            data-testid="result-merge"
            disabled={busy}
            onClick={() => void merge()}
          >
            {t("chat.requestDone.merge")}
          </button>
          <button
            type="button"
            className="btn btn--soft btn--sm"
            data-tip={t("chat.requestDone.closeAgentsTip")}
            data-testid="result-close"
            disabled={busy}
            onClick={() => (workersRunning > 0 ? setConfirmClose(true) : void close())}
          >
            {t("chat.requestDone.closeAgents")}
          </button>
        </span>
      )}
      {note !== null && <span className="muted">{note}</span>}
    </section>
  );
}

export default RequestResult;
