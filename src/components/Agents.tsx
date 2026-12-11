import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { ask } from "@tauri-apps/plugin-dialog";
import { useTranslation } from "react-i18next";
import { GitBranch, Play, Plus, Trash2 } from "lucide-react";
import type { SessionInfo } from "../hooks/useSessions";
import StatusDot, { visualStatus } from "./StatusDot";

export interface Agent {
  id: number;
  projectId: number;
  name: string;
  cliId: string | null;
  branch: string;
  baseBranch: string;
  worktreePath: string;
  createdAt: number;
}

interface CliInfo {
  id: string;
  name: string;
  installed: boolean;
}

interface Props {
  projectId: number;
  sessions: SessionInfo[];
  onOpen: (agent: Agent) => void;
  /** Appelé après création/suppression d'un agent. */
  onChanged?: () => void;
}

function Agents({ projectId, sessions, onOpen, onChanged }: Props) {
  const { t } = useTranslation();
  const [agents, setAgents] = useState<Agent[]>([]);
  const [clis, setClis] = useState<CliInfo[]>([]);
  const [error, setError] = useState<string>("");
  const [creating, setCreating] = useState<boolean>(false);
  const [name, setName] = useState<string>("");
  const [cliId, setCliId] = useState<string>("");

  const refresh = useCallback(async () => {
    try {
      setAgents(await invoke<Agent[]>("list_agents", { projectId }));
    } catch (e) {
      setError(String(e));
    }
  }, [projectId]);

  useEffect(() => {
    invoke<Agent[]>("list_agents", { projectId })
      .then(setAgents)
      .catch((e: unknown) => setError(String(e)));
  }, [projectId]);

  useEffect(() => {
    invoke<CliInfo[]>("detect_clis", { refresh: false })
      .then((list) => setClis(list.filter((c) => c.installed)))
      .catch(() => undefined);
  }, []);

  const startCreating = () => {
    if (creating) {
      setCreating(false);
      return;
    }
    setCreating(true);
    invoke<CliInfo[]>("detect_clis", { refresh: false })
      .then((list) => {
        const installed = list.filter((c) => c.installed);
        setClis(installed);
        setCliId((cur) => (cur === "" ? (installed[0]?.id ?? "") : cur));
      })
      .catch((e: unknown) => setError(String(e)));
  };

  const create = async () => {
    setError("");
    try {
      await invoke<Agent>("create_agent", {
        projectId,
        name,
        cliId: cliId === "" ? null : cliId,
      });
      setName("");
      setCreating(false);
      await refresh();
      onChanged?.();
    } catch (e) {
      setError(String(e));
    }
  };

  const remove = async (agent: Agent) => {
    if (!(await ask(t("agents.confirmRemove", { name: agent.name })))) return;
    const deleteBranch = await ask(t("agents.confirmBranch", { branch: agent.branch }));
    setError("");
    try {
      await invoke<void>("remove_agent", { id: agent.id, deleteBranch });
      await refresh();
      onChanged?.();
    } catch (e) {
      setError(String(e));
    }
  };

  const cliName = (id: string | null): string =>
    id === null ? t("agents.shell") : (clis.find((c) => c.id === id)?.name ?? id);

  return (
    <div className="agents">
      <div className="section-head">
        <span className="section-title">{t("agents.title")}</span>
        <button
          type="button"
          className="icon-btn"
          aria-label={t("agents.new")}
          title={t("agents.new")}
          aria-expanded={creating}
          onClick={startCreating}
        >
          <Plus size={14} aria-hidden="true" />
        </button>
      </div>
      {creating && (
        <form
          className="agent-form"
          onSubmit={(e) => {
            e.preventDefault();
            void create();
          }}
        >
          <label className="field">
            <span>{t("agents.name")}</span>
            <input
              autoFocus
              value={name}
              placeholder={t("agents.namePlaceholder")}
              onChange={(e) => setName(e.target.value)}
            />
          </label>
          <label className="field">
            <span>{t("agents.cli")}</span>
            <select value={cliId} onChange={(e) => setCliId(e.target.value)}>
              <option value="">{t("agents.shell")}</option>
              {clis.map((c) => (
                <option key={c.id} value={c.id}>
                  {c.name}
                </option>
              ))}
            </select>
          </label>
          <div className="row-actions">
            <button type="button" className="btn btn--ghost" onClick={() => setCreating(false)}>
              {t("agents.cancel")}
            </button>
            <button type="submit" className="btn btn--primary" disabled={name.trim() === ""}>
              {t("agents.create")}
            </button>
          </div>
        </form>
      )}
      {error !== "" && <p role="alert" className="alert">{error}</p>}
      {agents.length === 0 ? (
        !creating && (
          <div className="empty-inline">
            <p className="muted small">{t("agents.emptyHint")}</p>
            <button type="button" className="btn btn--soft" onClick={startCreating}>
              <Plus size={14} aria-hidden="true" /> {t("agents.new")}
            </button>
          </div>
        )
      ) : (
        <ul className="agent-list">
          {agents.map((a) => {
            const status = visualStatus(a.id, sessions);
            const label = t(`agents.status.${status}`);
            return (
              <li key={a.id} className="agent-row">
                <button
                  type="button"
                  className="agent-main"
                  aria-label={t("agents.openLabel", { name: a.name })}
                  title={`${label} · ${cliName(a.cliId)}`}
                  onClick={() => onOpen(a)}
                >
                  <StatusDot status={status} label={label} />
                  <span className="agent-text">
                    <span className="agent-name">{a.name}</span>
                    <span className="agent-branch mono">
                      <GitBranch size={11} aria-hidden="true" /> {a.branch}
                    </span>
                  </span>
                </button>
                <span className="row-hover">
                  <button
                    type="button"
                    className="icon-btn"
                    aria-label={t("agents.openLabel", { name: a.name })}
                    title={t("agents.open")}
                    onClick={() => onOpen(a)}
                  >
                    <Play size={13} aria-hidden="true" />
                  </button>
                  <button
                    type="button"
                    className="icon-btn icon-btn--danger"
                    aria-label={t("agents.removeLabel", { name: a.name })}
                    title={t("agents.remove")}
                    onClick={() => void remove(a)}
                  >
                    <Trash2 size={13} aria-hidden="true" />
                  </button>
                </span>
              </li>
            );
          })}
        </ul>
      )}
    </div>
  );
}

export default Agents;
