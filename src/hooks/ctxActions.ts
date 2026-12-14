import { invoke } from "@tauri-apps/api/core";
import type { TFunction } from "i18next";
import type { MenuItem } from "../components/ContextMenu";
import type { Agent } from "./data";
import type { SessionInfo } from "./data";
import { errMsg } from "./resource";

/** Sous-ensemble de useToast utile aux menus. */
export interface MenuToast {
  success: (m: string) => void;
  error: (m: string) => void;
}

export function copyAction(t: TFunction, toast: MenuToast, text: string): () => Promise<void> {
  return async () => {
    try {
      await navigator.clipboard.writeText(text);
      toast.success(t("ctx.copied"));
    } catch {
      toast.error(t("ctx.copyFailed"));
    }
  };
}

export function openDirAction(t: TFunction, toast: MenuToast, path: string): () => Promise<void> {
  return async () => {
    try {
      await invoke<void>("open_dir", { path });
    } catch (e) {
      toast.error(`${t("ctx.openFolderFailed")} : ${errMsg(e)}`);
    }
  };
}

interface AgentMenuArgs {
  t: TFunction;
  toast: MenuToast;
  agent: Agent;
  sessions: SessionInfo[];
  /** Entrées propres au contexte (ouvrir, coulisses, diff, aperçu…), placées en tête. */
  lead: MenuItem[];
  onResume?: (agent: Agent) => void | Promise<void>;
  onRemove?: (agent: Agent) => void | Promise<void>;
  /** Agent gardé par « Tout clôturer » : jeter ses fichiers non suivis et le retirer. */
  onDiscard?: (agent: Agent) => void | Promise<void>;
}

/** Menu commun d'un agent : entrées du contexte, arrêter / reprendre, copies, dossier, supprimer. */
export function agentMenu({ t, toast, agent, sessions, lead, onResume, onRemove, onDiscard }: AgentMenuArgs): MenuItem[] {
  const live = sessions.find((s) => s.agentId === agent.id && s.status === "running");
  const items: MenuItem[] = [...lead];
  if (live !== undefined) {
    items.push({
      id: "stop",
      label: t("ctx.stop"),
      onSelect: async () => {
        try {
          await invoke<void>("kill_terminal", { id: live.sessionId });
        } catch (e) {
          toast.error(errMsg(e));
        }
      },
    });
  } else if (agent.sessionState === "interrupted" && onResume !== undefined) {
    items.push({ id: "resume", label: t("ctx.resume"), onSelect: () => onResume(agent) });
  }
  items.push({ kind: "separator", id: "s1" });
  items.push({ id: "copy-branch", label: t("ctx.copyBranch"), onSelect: copyAction(t, toast, agent.branch) });
  items.push({ id: "copy-path", label: t("ctx.copyPath"), onSelect: copyAction(t, toast, agent.worktreePath) });
  items.push({ id: "open-dir", label: t("ctx.openFolder"), onSelect: openDirAction(t, toast, agent.worktreePath) });
  if (onDiscard !== undefined) {
    items.push({ kind: "separator", id: "s2d" });
    items.push({ id: "discard", label: t("ctx.discard"), danger: true, onSelect: () => onDiscard(agent) });
  }
  if (onRemove !== undefined) {
    items.push({ kind: "separator", id: "s2" });
    items.push({ id: "remove", label: t("ctx.remove"), danger: true, onSelect: () => onRemove(agent) });
  }
  return items;
}
