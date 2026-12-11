import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { ask } from "@tauri-apps/plugin-dialog";
import { useTranslation } from "react-i18next";
import type { SessionInfo } from "../hooks/useSessions";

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
}

function Agents({ projectId, sessions, onOpen }: Props) {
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
    } catch (e) {
      setError(String(e));
    }
  };

  const statusOf = (agentId: number): "running" | "exited" | "none" => {
    const own = sessions.filter((x) => x.agentId === agentId);
    if (own.some((x) => x.status === "running")) return "running";
    return own.length > 0 ? "exited" : "none";
  };

  const cliName = (id: string | null): string =>
    id === null ? t("agents.shell") : (clis.find((c) => c.id === id)?.name ?? id);

  return (
    <div>
      <strong>{t("agents.title")}</strong>{" "}
      <button type="button" onClick={startCreating}>
        {t("agents.new")}
      </button>
      {creating && (
        <form
          onSubmit={(e) => {
            e.preventDefault();
            void create();
          }}
        >
          <label>
            {t("agents.name")} <input value={name} onChange={(e) => setName(e.target.value)} />
          </label>{" "}
          <label>
            {t("agents.cli")}{" "}
            <select value={cliId} onChange={(e) => setCliId(e.target.value)}>
              <option value="">{t("agents.shell")}</option>
              {clis.map((c) => (
                <option key={c.id} value={c.id}>
                  {c.name}
                </option>
              ))}
            </select>
          </label>{" "}
          <button type="submit" disabled={name.trim() === ""}>
            {t("agents.create")}
          </button>
        </form>
      )}
      {error !== "" && <p role="alert">{error}</p>}
      {agents.length === 0 ? (
        <p>{t("agents.empty")}</p>
      ) : (
        <ul>
          {agents.map((a) => (
            <li key={a.id}>
              <strong>{a.name}</strong> <small>{a.branch}</small> <small>{cliName(a.cliId)}</small>{" "}
              <small>{t(`agents.status.${statusOf(a.id)}`)}</small>{" "}
              <button
                type="button"
                aria-label={t("agents.openLabel", { name: a.name })}
                onClick={() => onOpen(a)}
              >
                {t("agents.open")}
              </button>{" "}
              <button
                type="button"
                aria-label={t("agents.removeLabel", { name: a.name })}
                onClick={() => void remove(a)}
              >
                {t("agents.remove")}
              </button>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

export default Agents;
