import { useDraft } from "../hooks/useDraft";
import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { ask } from "@tauri-apps/plugin-dialog";
import { useTranslation } from "react-i18next";
import { Archive, Bot, ChevronRight, GitBranch, Loader2, Plus } from "lucide-react";
import { agentsRes, clisRes, launchable, settingsRes, type Agent } from "../hooks/data";
import { errMsg } from "../hooks/resource";
import { useToast } from "../hooks/useToast";
import { useIntent, type TrySkill } from "../hooks/intents";
import { skillsLibTry } from "../hooks/skills";
import { bestofGroupsRes } from "../hooks/bestof";
import type { SessionInfo } from "../hooks/useSessions";
import { profilesRes } from "../hooks/profiles";
import { askDiscard, closeRequest, closeSummary, useKeptIds } from "../hooks/closeRequest";
import { ctxProps } from "./ContextMenu";
import { agentMenu } from "../hooks/ctxActions";
import { buildAgentTree, type TreeNode } from "../hooks/agentTree";
import StatusDot, { visualStatus } from "./StatusDot";

export type { Agent } from "../hooks/data";

interface Props {
  projectId: number;
  sessions: SessionInfo[];
  onOpen: (agent: Agent) => void;
  /** Ouvre les coulisses de l'agent dans le tiroir du projet. */
  onBackstage: (agent: Agent) => void;
  /** Agent dont le terminal est en cours d'ouverture. */
  openingId?: number | null;
  /** Appelé après création/suppression d'un agent. */
  onChanged?: () => void;
  /** Sous une station : ne montre que ces agents, sans en-tête ni formulaire de création. */
  ids?: number[];
}

/** CLI qui lit les skills copiées dans `.claude/skills` du worktree. */
const SKILL_CLI = "claude";

function Agents({ projectId, sessions, onOpen, onBackstage, openingId = null, onChanged, ids }: Props) {
  const { t } = useTranslation();
  const toast = useToast();
  const { data, loading, error: loadError, reload } = agentsRes.use(projectId);
  const bare = ids !== undefined;
  const allAgents = data ?? [];
  const agents = ids === undefined ? allAgents : allAgents.filter((a) => ids.includes(a.id));
  const clisState = clisRes.use("all");
  const allClis = clisState.data ?? [];
  const clis = allClis.filter(launchable);
  const defaultCliId = settingsRes.use("all").data?.defaultCliId ?? null;
  const [creating, setCreating] = useState<boolean>(false);
  const [busy, setBusy] = useState<boolean>(false);
  const [removingId, setRemovingId] = useState<number | null>(null);
  const [name, setName, clearName] = useDraft(`newAgent:${projectId}`);
  const [cliId, setCliId] = useState<string>("");
  const [profileId, setProfileId] = useState<string>("");
  const [trySkill, setTrySkill] = useState<TrySkill | null>(null);
  const [compare, setCompare] = useState<boolean>(false);
  const profiles = profilesRes.use("all").data ?? [];
  const profileOf = (a: Agent) => profiles.find((p) => p.id === a.profileId);

  const closeForm = () => {
    setCreating(false);
    setTrySkill(null);
    setCompare(false);
  };

  const startCreating = () => {
    if (creating) {
      closeForm();
      return;
    }
    setCreating(true);
    const preferred = clis.find((c) => c.id === defaultCliId)?.id ?? clis[0]?.id ?? "";
    const dev = profiles.find((p) => p.role === "dev" && p.builtin) ?? profiles[0];
    setProfileId(dev === undefined ? "" : String(dev.id));
    setCliId(clis.find((c) => c.id === dev?.cliId)?.id ?? preferred);
  };

  // Palette de commandes : « Nouvel agent » ouvre le formulaire.
  useIntent("newAgent", bare ? null : projectId, (intent) => {
    if (!creating) startCreating();
    setTrySkill(intent.trySkill ?? null);
    setCompare(false);
    // « Essayer » : la skill n'est lue que par Claude Code.
    if (intent.trySkill !== undefined && clis.some((c) => c.id === SKILL_CLI)) setCliId(SKILL_CLI);
  });
  const skillBlocked = trySkill !== null && cliId !== SKILL_CLI;

  const changeProfile = (value: string) => {
    setProfileId(value);
    const p = profiles.find((x) => String(x.id) === value);
    if (p !== undefined && clis.some((c) => c.id === p.cliId)) setCliId(p.cliId);
  };

  const create = async () => {
    if (busy) return;
    setBusy(true);
    try {
      const profile = profileId === "" ? null : Number(profileId);
      const made =
        trySkill === null
          ? [
              await invoke<Agent>("create_agent", {
                projectId,
                name,
                cliId: cliId === "" ? null : cliId,
                profileId: profile,
              }),
            ]
          : await skillsLibTry({
              projectId,
              name,
              cliId: cliId === "" ? null : cliId,
              profileId: profile,
              owner: trySkill.owner,
              repo: trySkill.repo,
              skill: trySkill.skill,
              compare,
            });
      agentsRes.set(projectId, [...agents, ...made]);
      if (made.length > 1) void bestofGroupsRes.reload(projectId);
      clearName();
      closeForm();
      onChanged?.();
      toast.success(t("agents.created", { name: made.map((a) => a.name).join(", ") }));
    } catch (e) {
      toast.error(`${t("agents.createFailed")} : ${errMsg(e)}`);
    } finally {
      setBusy(false);
    }
  };

  const remove = async (agent: Agent) => {
    if (!(await ask(t("agents.confirmRemove", { name: agent.name })))) return;
    const deleteBranch = await ask(t("agents.confirmBranch", { branch: agent.branch }));
    setRemovingId(agent.id);
    try {
      await invoke<void>("remove_agent", { id: agent.id, deleteBranch });
      agentsRes.set(
        projectId,
        agents.filter((a) => a.id !== agent.id),
      );
      onChanged?.();
      toast.success(t("agents.removed", { name: agent.name }));
    } catch (e) {
      toast.error(`${t("agents.removeFailed")} : ${errMsg(e)}`);
    } finally {
      setRemovingId(null);
    }
  };

  const statusOf = (a: Agent) => visualStatus(a.id, sessions, a.sessionState, a.sessionExit);
  const anyRunning = agents.some((a) => statusOf(a) === "running");
  const anyFinished = agents.some((a) => a.sessionState === "exited" || ["ok", "failed"].includes(statusOf(a)));
  const [confirmClose, setConfirmClose] = useState(false);
  const keptIds = useKeptIds(projectId);

  const closeAll = async () => {
    setConfirmClose(false);
    setBusy(true);
    try {
      const report = await closeRequest(projectId);
      onChanged?.();
      toast.success(closeSummary(t, report));
    } catch (e) {
      toast.error(`${t("chat.requestDone.closeFailed")} : ${errMsg(e)}`);
    } finally {
      setBusy(false);
    }
  };

  const foldKey = `agentsFolded:${projectId}`;
  const [collapsed, setCollapsed] = useState<Set<number>>(() => {
    try {
      const raw: unknown = JSON.parse(localStorage.getItem(foldKey) ?? "[]");
      return new Set(Array.isArray(raw) ? raw.filter((n): n is number => typeof n === "number") : []);
    } catch {
      return new Set();
    }
  });
  const toggleFold = (id: number) => {
    const next = new Set(collapsed);
    if (!next.delete(id)) next.add(id);
    setCollapsed(next);
    localStorage.setItem(foldKey, JSON.stringify([...next]));
  };
  const [showClosed, setShowClosed] = useState(false);
  const isClosed = (a: Agent) => a.sessionState === "exited" && statusOf(a) !== "running";
  const tree = buildAgentTree(
    agents.filter((a) => !isClosed(a)),
    collapsed,
  );
  const closedNodes = agents.filter(isClosed).map((item) => ({ item, depth: 0, children: 0, last: false }));
  const rows: (TreeNode<Agent> | "head")[] = [
    ...tree,
    ...(closedNodes.length > 0 ? (["head"] as const) : []),
    ...(showClosed ? closedNodes : []),
  ];

  const cliName = (id: string | null): string =>
    id === null ? t("agents.shell") : (allClis.find((c) => c.id === id)?.name ?? id);

  return (
    <div className={bare ? "agents agents--bare" : "agents"}>
      {!bare && <div className="section-head">
        <span className="section-title with-icon">
          <Bot size={16} aria-hidden="true" />
          {t("agents.title")}
        </span>
        {anyFinished && (
          <button
            type="button"
            className="icon-btn"
            aria-label={t("agents.closeAll")}
            title={t("agents.closeAll")}
            disabled={busy}
            onClick={() => (anyRunning ? setConfirmClose(true) : void closeAll())}
          >
            <Archive size={14} aria-hidden="true" />
          </button>
        )}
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
      </div>}
      {confirmClose && (
        <div className="chat-newreq" role="alert">
          <span>{t("chat.closeRequest.confirm")}</span>
          <button type="button" className="btn btn--soft btn--sm" disabled={busy} onClick={() => void closeAll()}>
            {t("chat.newRequest.yes")}
          </button>
          <button type="button" className="btn btn--soft btn--sm" disabled={busy} onClick={() => setConfirmClose(false)}>
            {t("chat.newRequest.cancel")}
          </button>
        </div>
      )}
      {creating && !bare && (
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
              disabled={busy}
              onChange={(e) => setName(e.target.value)}
            />
            {clisState.data === undefined && clisState.loading && (
              <span className="busy-note" role="status">
                <Loader2 size={12} className="spin" aria-hidden="true" /> {t("agents.clisLoading")}
              </span>
            )}
          </label>
          {trySkill !== null && (
            <div className="field" data-testid="try-skill">
              <span>
                {t("skillsLib.try.tested")} : <strong>{trySkill.name}</strong>
              </span>
              <label className="bench-check">
                <input
                  type="checkbox"
                  checked={compare}
                  disabled={busy}
                  data-testid="try-compare"
                  onChange={(e) => setCompare(e.target.checked)}
                />
                <span className="small">{t("skillsLib.try.compare")}</span>
              </label>
              {compare && (
                <span className="muted small" role="note" data-testid="try-cost">
                  {t("skillsLib.try.cost")}
                </span>
              )}
              {skillBlocked && (
                <span className="muted small" role="note">
                  {t("skillsLib.try.cliOnly")}
                </span>
              )}
            </div>
          )}
          <label className="field">
            <span>{t("agents.profile")}</span>
            <select value={profileId} disabled={busy} onChange={(e) => changeProfile(e.target.value)}>
              <option value="">{t("agents.noProfile")}</option>
              {profiles.map((p) => (
                <option key={p.id} value={p.id}>
                  {p.name === t(`roles.${p.role}`) ? p.name : `${p.name} · ${t(`roles.${p.role}`)}`}
                </option>
              ))}
            </select>
          </label>
          <label className="field">
            <span>{t("agents.cli")}</span>
            <select value={cliId} disabled={busy} onChange={(e) => setCliId(e.target.value)}>
              <option value="">{t("agents.shell")}</option>
              {clis.map((c) => (
                <option
                  key={c.id}
                  value={c.id}
                  disabled={trySkill !== null && c.id !== SKILL_CLI}
                  title={trySkill !== null && c.id !== SKILL_CLI ? t("skillsLib.try.cliOnly") : undefined}
                >
                  {c.name}
                </option>
              ))}
            </select>
          </label>
          <div className="row-actions">
            <button type="button" className="btn btn--ghost" disabled={busy} onClick={closeForm}>
              {t("agents.cancel")}
            </button>
            <button type="submit" className="btn btn--primary" disabled={busy || name.trim() === "" || skillBlocked} aria-busy={busy}>
              {busy && <Loader2 size={14} className="spin" aria-hidden="true" />}
              {busy ? t("agents.creating") : t("agents.create")}
            </button>
          </div>
        </form>
      )}
      {data === undefined && loading && (
        <div className="skeleton-list" role="status" aria-label={t("agents.loading")}>
          <span className="skeleton skeleton-row" />
        </div>
      )}
      {data === undefined && !loading && loadError !== "" && (
        <div className="empty-inline">
          <p role="alert" className="alert">{`${t("agents.loadFailed")} : ${loadError}`}</p>
          <button type="button" className="btn btn--soft" onClick={() => void reload()}>
            {t("projects.retry")}
          </button>
        </div>
      )}
      {data === undefined ? null : agents.length === 0 ? (
        !creating && !bare && (
          <div className="empty-inline">
            <p className="muted small">{t("agents.emptyHint")}</p>
            <button type="button" className="btn btn--soft" onClick={startCreating}>
              <Plus size={14} aria-hidden="true" /> {t("agents.new")}
            </button>
          </div>
        )
      ) : (
        <>
          {tree.length === 0 && !bare && (
            <p className="muted small agent-none-active" data-testid="agents-none-active">
              {t("agents.noneActive")}
            </p>
          )}
        <ul className="agent-list" role="tree">
          {rows.map((row) => {
            if (row === "head") {
              return (
                <li key="closed-head" role="none" className="agent-closed-head">
                  <button
                    type="button"
                    className="agent-closed-toggle"
                    aria-expanded={showClosed}
                    onClick={() => setShowClosed((v) => !v)}
                  >
                    <ChevronRight size={12} className={showClosed ? "agent-fold-open" : ""} aria-hidden="true" />
                    {t("agents.closedGroup", { count: closedNodes.length })}
                  </button>
                </li>
              );
            }
            const { item: a, depth, children, last } = row;
            const status = visualStatus(a.id, sessions, a.sessionState, a.sessionExit);
            const label = t(`agents.status.${status}`);
            const rowBusy = removingId === a.id || openingId === a.id;
            const isCollapsed = collapsed.has(a.id);
            const role = profileOf(a)?.role;
            return (
              <li
                key={a.id}
                role="treeitem"
                aria-level={depth + 1}
                aria-expanded={children > 0 ? !isCollapsed : undefined}
                aria-selected={false}
                className={`agent-row agent-row--${status}${depth > 0 ? " agent-row--child" : ""}${last && depth > 0 ? " agent-row--last" : ""}${a.sessionState === "exited" ? " agent-row--closed" : ""}`}
                style={{ marginLeft: depth * 14 }}
                {...ctxProps(() =>
                  agentMenu({
                    t,
                    toast,
                    agent: a,
                    sessions,
                    lead: [
                      { id: "open", label: t("ctx.open"), disabled: rowBusy, onSelect: () => onOpen(a) },
                      { id: "backstage", label: t("ctx.backstage"), onSelect: () => onBackstage(a) },
                    ],
                    onResume: async (ag) => {
                      try {
                        await invoke("resume_agent_cmd", { agentId: ag.id });
                      } catch (e) {
                        toast.error(errMsg(e));
                      }
                      void reload();
                    },
                    onRemove: remove,
                    onDiscard: keptIds.has(a.id)
                      ? (ag) => askDiscard(ag.id, ag.name).catch((e: unknown) => toast.error(errMsg(e)))
                      : undefined,
                  }),
                )}
              >
                {children > 0 ? (
                  <button
                    type="button"
                    className="agent-fold"
                    aria-label={t(isCollapsed ? "agents.expandTree" : "agents.collapseTree", { name: a.name })}
                    onClick={() => toggleFold(a.id)}
                  >
                    <ChevronRight size={12} className={isCollapsed ? "" : "agent-fold-open"} aria-hidden="true" />
                  </button>
                ) : (
                  <span className="agent-fold agent-fold--none" aria-hidden="true" />
                )}
                <button
                  type="button"
                  className="agent-main"
                  aria-label={t("agents.openLabel", { name: a.name })}
                  title={`${a.name} · ${a.branch} · ${label} · ${cliName(a.cliId)}`}
                  disabled={rowBusy}
                  aria-busy={rowBusy}
                  onClick={() => onOpen(a)}
                >
                  {rowBusy ? <Loader2 size={12} className="spin" aria-hidden="true" /> : <StatusDot status={status} label={label} />}
                  <span className="agent-text">
                    <span className="agent-name">{a.name}</span>
                    <span className="agent-branch mono">
                      <GitBranch size={11} aria-hidden="true" />
                      <span>{a.branch.replace(/^psas\//, "")}</span>
                    </span>
                    {role !== undefined && <span className="agent-role">{t(`roles.${role}`)}</span>}
                  </span>
                </button>
              </li>
            );
          })}
        </ul>
        </>
      )}
    </div>
  );
}

export default Agents;
