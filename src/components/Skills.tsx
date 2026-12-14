import { useEffect, useMemo, useState } from "react";
import { ask } from "@tauri-apps/plugin-dialog";
import { openUrl } from "@tauri-apps/plugin-opener";
import { useTranslation } from "react-i18next";
import {
  Check,
  Download,
  ExternalLink,
  FlaskConical,
  Library,
  PackageCheck,
  RefreshCw,
  Search,
  ShieldAlert,
  Star,
  Trash2,
} from "lucide-react";
import "../skills.css";
import { ctxProps } from "./ContextMenu";
import { copyAction } from "../hooks/ctxActions";
import Markdown from "./Markdown";
import SkillsLibSettings from "./SkillsLibSettings";
import SkillPacks from "./SkillPacks";
import SkillInstall from "./SkillInstall";
import InfoTip from "./InfoTip";
import { profilesRes } from "../hooks/profiles";
import { libErrorText } from "./libErrorText";
import { errMsg } from "../hooks/resource";
import { useToast } from "../hooks/useToast";
import { projectsRes } from "../hooks/data";
import type { AuditItem } from "../hooks/audit";
import {
  activateSkill,
  auditInstalled,
  deactivateSkill,
  installedRes,
  libConfigRes,
  parseTarget,
  removeSkill,
  repoDetail,
  searchRepos,
  setLibConfig,
  skillDoc,
  takePendingQuery,
  type Cached,
  type InstalledSkill,
  type InstallTarget,
  type RepoDetail,
  type RepoInfo,
  type Scope,
  type SearchResult,
  type SkillDoc,
  type SkillRef,
  trySkillIn,
} from "../hooks/skills";

type Sort = "stars" | "updated" | "name";

const fmtDate = (iso: string): string => {
  const d = new Date(iso);
  return Number.isNaN(d.getTime()) ? iso : d.toLocaleDateString();
};

function AuditBlock({ item }: { item: AuditItem }) {
  const { t } = useTranslation();
  return (
    <div className="skills-audit" data-testid="skills-audit" data-risk={item.risk}>
      <div className="audit-item-head">
        <span className={`risk risk--${item.risk}`} data-testid="skills-audit-risk">
          {t(`audit.risk.${item.risk}`)}
        </span>
        <strong>{t("skillsLib.auditTitle")}</strong>
      </div>
      <ul className="audit-reasons small">
        {item.reasons.map((r) => (
          <li key={r.code} className={`audit-reason audit-reason--${r.level}`}>
            {t(`audit.reasons.${r.code}` as "audit.reasons.none")}
            {r.detail !== "" && <span className="muted mono"> · {r.detail}</span>}
          </li>
        ))}
      </ul>
      {item.risk === "high" && (
        <p className="alert alert--warn small" role="alert">
          <ShieldAlert size={14} aria-hidden="true" /> {t("skillsLib.auditHigh")}
        </p>
      )}
    </div>
  );
}

/** Une skill installée : audit obligatoire visible, activation globale ou par projet, retrait. */
export function InstalledCard({ s }: { s: InstalledSkill }) {
  const { t } = useTranslation();
  const toast = useToast();
  const projects = projectsRes.use("all").data ?? [];
  const [audit, setAudit] = useState<AuditItem | null>(null);
  const [projectId, setProjectId] = useState<number | null>(null);
  const [pointer, setPointer] = useState<boolean>(true);
  const [busy, setBusy] = useState<boolean>(false);
  const [effective, setEffective] = useState<string[] | null>(null);
  const selected = projectId ?? projects[0]?.id ?? null;

  useEffect(() => {
    let alive = true;
    auditInstalled(s.owner, s.repo, s.skill)
      .then((a) => {
        if (alive) setAudit(a);
      })
      .catch(() => undefined);
    return () => {
      alive = false;
    };
  }, [s.owner, s.repo, s.skill, s.installedAt]);

  const guard = async (fn: () => Promise<void>) => {
    setBusy(true);
    try {
      await fn();
    } catch (e) {
      toast.error(libErrorText(t, e));
    } finally {
      setBusy(false);
    }
  };

  const activate = (scope: Scope, pid: number | null) =>
    guard(async () => {
      if (audit?.risk === "high" && !(await ask(t("skillsLib.confirmHigh", { name: s.name }), { kind: "warning" }))) {
        return;
      }
      const r = await activateSkill({
        owner: s.owner,
        repo: s.repo,
        skill: s.skill,
        scope,
        projectId: pid,
        confirmHigh: audit?.risk === "high",
        agentsPointer: pointer,
      });
      setEffective(r.effective);
      toast.success(t("skillsLib.activated", { name: s.name }));
    });

  const deactivate = (scope: Scope, pid: number | null) =>
    guard(async () => {
      await deactivateSkill(s.owner, s.repo, s.skill, scope, pid);
      toast.success(t("skillsLib.deactivated", { name: s.name }));
    });

  const remove = () =>
    guard(async () => {
      if (!(await ask(t("skillsLib.removeConfirm", { name: s.name }), { kind: "warning" }))) return;
      await removeSkill(s.owner, s.repo, s.skill);
    });

  const projectActive = selected !== null && s.activeProjects.includes(selected);
  const projectNames = s.activeProjects
    .map((id) => projects.find((p) => p.id === id)?.name ?? `#${id}`)
    .join(", ");
  const profiles = profilesRes.use("all").data ?? [];
  const preferring = profiles.filter((p) => p.skills.includes(s.name)).map((p) => p.name);
  const usedByParts = [
    s.activeGlobal ? t("backstage.usedByGlobal") : null,
    s.activeProjects.length > 0 ? t("backstage.usedByProjects", { names: projectNames }) : null,
    preferring.length > 0 ? t("backstage.usedByProfiles", { names: preferring.join(", ") }) : null,
  ].filter((x): x is string => x !== null);
  const usedBy = usedByParts.length > 0 ? usedByParts.join(" · ") : t("backstage.usedByNone");

  return (
    <div className="skills-card" data-testid={`skills-installed-${s.skill}`}>
      <div className="skills-card-head">
        <PackageCheck size={16} aria-hidden="true" />
        <strong>{s.name}</strong>
        <span className="muted small mono">
          {s.owner}/{s.repo}
        </span>
        {s.activeGlobal && <span className="tag tag--live">{t("skillsLib.activeGlobal")}</span>}
        {s.activeProjects.length > 0 && (
          <span className="tag tag--live" data-testid="skills-active-projects">
            {t("skillsLib.activeProjects", { names: projectNames })}
          </span>
        )}
      </div>
      {s.description !== "" && <p className="muted small">{s.description}</p>}
      <p className="muted small skill-used" data-testid="skills-used-by">
        <span>
          {t("backstage.usedBy")} : {usedBy}
        </span>
        <InfoTip label={t("backstage.skillsHow")} testId="skills-how-tip">
          {t("backstage.skillsHowTip")}
        </InfoTip>
      </p>
      {audit === null ? (
        <p className="muted small">{t("skillsLib.auditLoading")}</p>
      ) : (
        <AuditBlock item={audit} />
      )}
      <div className="skills-activate">
        <div className="skills-activate-row">
          <button
            type="button"
            className="btn btn--soft btn--sm"
            disabled={busy || audit === null}
            data-testid="skills-global-toggle"
            onClick={() => void (s.activeGlobal ? deactivate("global", null) : activate("global", null))}
          >
            {s.activeGlobal ? t("skillsLib.deactivateGlobal") : t("skillsLib.activateGlobal")}
          </button>
        </div>
        <div className="skills-activate-row">
          <select
            value={selected ?? ""}
            aria-label={t("skillsLib.projectSelect")}
            data-testid="skills-project-select"
            disabled={projects.length === 0}
            onChange={(e) => setProjectId(Number(e.target.value))}
          >
            {projects.map((p) => (
              <option key={p.id} value={p.id}>
                {p.name}
              </option>
            ))}
          </select>
          <button
            type="button"
            className="btn btn--soft btn--sm"
            disabled={busy || audit === null || selected === null}
            data-testid="skills-project-toggle"
            onClick={() => void (projectActive ? deactivate("project", selected) : activate("project", selected))}
          >
            {projectActive ? t("skillsLib.deactivateProject") : t("skillsLib.activateProject")}
          </button>
          <button
            type="button"
            className="btn btn--primary btn--sm"
            disabled={selected === null}
            data-testid="skills-try"
            title={t("skillsLib.try.hint")}
            onClick={() =>
              selected !== null &&
              trySkillIn(selected, { owner: s.owner, repo: s.repo, skill: s.skill, name: s.name })
            }
          >
            <FlaskConical size={14} aria-hidden="true" /> {t("skillsLib.try.button")}
          </button>
          <label className="bench-check">
            <input
              type="checkbox"
              checked={pointer}
              data-testid="skills-pointer"
              onChange={(e) => setPointer(e.target.checked)}
            />
            <span className="small">{t("skillsLib.pointer")}</span>
          </label>
        </div>
        <p className="muted small" data-testid="skills-effective">
          {effective === null
            ? t("skillsLib.effectiveHint")
            : t("skillsLib.effective", { clis: effective.map((c) => t(`skillsLib.cli.${c}` as "skillsLib.cli.claude")).join(", ") })}
        </p>
        {s.skipped > 0 && <p className="muted small">{t("skillsLib.skipped", { count: s.skipped })}</p>}
        <button type="button" className="btn btn--ghost btn--sm" disabled={busy} data-testid="skills-remove" onClick={() => void remove()}>
          <Trash2 size={14} aria-hidden="true" /> {t("skillsLib.remove")}
        </button>
      </div>
    </div>
  );
}

function RepoDetailPane({ repo, currentProjectId }: { repo: RepoInfo; currentProjectId: number | null }) {
  const { t } = useTranslation();
  const toast = useToast();
  const installed = installedRes.use("all").data ?? [];
  const [tab, setTab] = useState<"readme" | "skills">("readme");
  const [refresh, setRefresh] = useState<number>(0);
  const [det, setDet] = useState<{ key: string; data: Cached<RepoDetail> | null; error: string } | null>(null);
  const key = `${repo.fullName}#${refresh}`;
  const [dir, setDir] = useState<string | null>(null);
  const [doc, setDoc] = useState<{ key: string; data: SkillDoc | null; error: string } | null>(null);
  const [flowDir, setFlowDir] = useState<string | null>(null);

  useEffect(() => {
    let alive = true;
    repoDetail(repo.owner, repo.name, refresh > 0)
      .then((data) => {
        if (alive) setDet({ key, data, error: "" });
      })
      .catch((e: unknown) => {
        if (alive) setDet({ key, data: null, error: libErrorText(t, e) });
      });
    return () => {
      alive = false;
    };
  }, [repo.owner, repo.name, refresh, key, t]);

  const loaded = det !== null && det.key === key ? det : null;
  const detail = loaded?.data?.value ?? null;
  const skills: SkillRef[] = detail?.skills ?? [];
  const current = skills.find((s) => s.dir === dir) ?? null;
  const mineCount = installed.filter((i) => i.owner === repo.owner && i.repo === repo.name).length;
  const docKey = current === null ? "" : `${repo.fullName}/${current.dir}`;

  useEffect(() => {
    if (current === null) return;
    let alive = true;
    skillDoc(repo.owner, repo.name, current.dir)
      .then((c) => {
        if (alive) setDoc({ key: docKey, data: c.value, error: "" });
      })
      .catch((e: unknown) => {
        if (alive) setDoc({ key: docKey, data: null, error: libErrorText(t, e) });
      });
    return () => {
      alive = false;
    };
    // `current` change avec `docKey`.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [docKey, repo.owner, repo.name, t]);

  const shownDoc = doc !== null && doc.key === docKey ? doc : null;
  const installedOne =
    current === null
      ? undefined
      : installed.find((i) => i.owner === repo.owner && i.repo === repo.name && i.skill === current.folder);

  return (
    <div className="skills-detail" data-testid="skills-detail">
      <header className="skills-detail-head">
        <h2 className="skills-detail-title mono">{repo.fullName}</h2>
        <span className="skills-stars">
          <Star size={14} aria-hidden="true" /> {repo.stars.toLocaleString()}
        </span>
        <button
          type="button"
          className="btn btn--ghost btn--sm"
          onClick={() => void openUrl(repo.htmlUrl).catch((e: unknown) => toast.error(errMsg(e)))}
        >
          <ExternalLink size={14} aria-hidden="true" /> {t("skillsLib.openGithub")}
        </button>
        <button type="button" className="btn btn--ghost btn--sm" onClick={() => setRefresh((n) => n + 1)}>
          <RefreshCw size={14} aria-hidden="true" /> {t("skillsLib.refresh")}
        </button>
      </header>
      <div className="skills-tabs" role="tablist">
        <button type="button" role="tab" aria-selected={tab === "readme"} data-testid="skills-tab-readme" onClick={() => setTab("readme")}>
          {t("skillsLib.readme")}
        </button>
        <button type="button" role="tab" aria-selected={tab === "skills"} data-testid="skills-tab-skills" onClick={() => setTab("skills")}>
          {mineCount > 0 && skills.length > 0
            ? t("skillsLib.repoSkillsPartial", { count: skills.length, installed: mineCount })
            : t("skillsLib.repoSkills", { count: skills.length })}
        </button>
      </div>
      {loaded === null && <p className="muted small">{t("skillsLib.loading")}</p>}
      {loaded !== null && loaded.error !== "" && (
        <p role="alert" className="alert">
          {loaded.error}
        </p>
      )}
      {loaded?.data?.stale === true && <p className="muted small">{t("skillsLib.stale")}</p>}
      {detail !== null && tab === "readme" && (
        <div className="skills-pane" data-testid="skills-readme">
          {detail.readme === null ? (
            <p className="muted small">{t("skillsLib.noReadme")}</p>
          ) : (
            <Markdown text={detail.readme} owner={repo.owner} repo={repo.name} />
          )}
        </div>
      )}
      {detail !== null && tab === "skills" && (
        <div className="skills-pane">
          {detail.truncated && <p className="muted small">{t("skillsLib.truncated")}</p>}
          {skills.length === 0 ? (
            <p className="muted small">{t("skillsLib.noSkills")}</p>
          ) : (
            <ul className="skills-repo-skills" data-testid="skills-repo-skills">
              {skills.map((s) => (
                <li
                  key={s.dir}
                  {...ctxProps(() => [
                    ...(installed.some((i) => i.owner === repo.owner && i.repo === repo.name && i.skill === s.folder)
                      ? []
                      : [{ id: "install", label: t("ctx.install"), onSelect: () => { setDir(s.dir); setFlowDir(s.dir); } }]),
                    { id: "copy", label: t("ctx.copyName"), onSelect: copyAction(t, toast, s.folder) },
                    {
                      id: "github",
                      label: t("ctx.openGithub"),
                      onSelect: () => void openUrl(`${repo.htmlUrl}/tree/HEAD/${s.dir}`).catch((e: unknown) => toast.error(errMsg(e))),
                    },
                  ])}
                >
                  <button
                    type="button"
                    className="skills-skill-btn"
                    aria-pressed={s.dir === dir}
                    data-testid={`skills-skill-${s.folder}`}
                    onClick={() => setDir(s.dir)}
                  >
                    <span className="mono">{s.folder}</span>
                    <span className="muted small mono">{s.dir === "" ? "/" : s.dir}</span>
                  </button>
                </li>
              ))}
            </ul>
          )}
          {current !== null && (
            <div className="skills-skill-doc">
              {shownDoc === null && <p className="muted small">{t("skillsLib.loading")}</p>}
              {shownDoc?.error !== undefined && shownDoc.error !== "" && (
                <p role="alert" className="alert">
                  {shownDoc.error}
                </p>
              )}
              {shownDoc?.data != null && (
                <>
                  <div className="skills-install-bar">
                    <strong>{shownDoc.data.name}</strong>
                    {installedOne === undefined ? (
                      <button
                        type="button"
                        className="btn btn--primary btn--sm"
                        disabled={flowDir === current.dir}
                        data-testid="skills-install"
                        onClick={() => setFlowDir(current.dir)}
                      >
                        <Download size={14} aria-hidden="true" /> {t("skillsLib.install")}
                      </button>
                    ) : (
                      <span className="tag tag--live">{t("skillsLib.installedTag")}</span>
                    )}
                  </div>
                  {flowDir === current.dir && (
                    <SkillInstall
                      target={{ owner: repo.owner, repo: repo.name, gitRef: "HEAD", path: current.dir }}
                      currentProjectId={currentProjectId}
                      onClose={() => setFlowDir(null)}
                    />
                  )}
                  {installedOne !== undefined && <InstalledCard s={installedOne} />}
                  <Markdown text={shownDoc.data.markdown} owner={repo.owner} repo={repo.name} />
                </>
              )}
            </div>
          )}
        </div>
      )}
    </div>
  );
}

/** Vue « Skills » : explorateur de skills trouvées sur GitHub et skills installées. */
function Skills({ currentProjectId = null }: { currentProjectId?: number | null }) {
  const { t } = useTranslation();
  const cfg = libConfigRes.use("all").data;
  const installedData = installedRes.use("all").data;
  const installed = useMemo(() => installedData ?? [], [installedData]);
  const toast = useToast();
  const [view, setView] = useState<"explore" | "installed" | "packs">("explore");
  const [text, setText] = useState<string>(() => takePendingQuery() ?? "");
  const [req, setReq] = useState<{ text: string; refresh: boolean; n: number }>(() => ({
    text,
    refresh: false,
    n: 0,
  }));
  const [res, setRes] = useState<{ n: number; data: Cached<SearchResult> | null; error: string }>({
    n: -1,
    data: null,
    error: "",
  });
  const [sort, setSort] = useState<Sort>("stars");
  const [selected, setSelected] = useState<string | null>(null);
  const [stars, setStars] = useState<string | null>(null);
  const [gh, setGh] = useState<string>("");
  const [ghErr, setGhErr] = useState<string>("");
  const [ghFlow, setGhFlow] = useState<{ target: InstallTarget; n: number } | null>(null);
  const [cardFlow, setCardFlow] = useState<string | null>(null);
  const [filter, setFilter] = useState<"all" | "active">("all");
  const enabled = cfg?.enabled === true;
  const minStars = cfg?.minStars ?? 50;

  useEffect(() => {
    if (!enabled) return;
    let alive = true;
    searchRepos(req.text, req.refresh)
      .then((data) => {
        if (alive) setRes({ n: req.n, data, error: "" });
      })
      .catch((e: unknown) => {
        if (alive) setRes({ n: req.n, data: null, error: libErrorText(t, e) });
      });
    return () => {
      alive = false;
    };
  }, [req, enabled, minStars, t]);

  const loading = enabled && res.n !== req.n;
  const repos = useMemo(() => {
    const list = [...(res.n === req.n ? (res.data?.value.repos ?? []) : [])];
    list.sort((a, b) => {
      if (sort === "name") return a.fullName.localeCompare(b.fullName);
      if (sort === "updated") return b.updatedAt.localeCompare(a.updatedAt);
      return b.stars - a.stars;
    });
    if (filter === "all") return list;
    return list.filter((r) => {
      const mine = installed.filter((i) => i.owner === r.owner && i.repo === r.name);
      return mine.some((i) => i.activeGlobal || i.activeProjects.length > 0);
    });
  }, [res, req.n, sort, filter, installed]);
  const repo = repos.find((r) => r.fullName === selected) ?? null;

  const submitGh = () => {
    if (gh.trim() === "") return;
    setGhErr("");
    parseTarget(gh)
      .then((target) => setGhFlow((f) => ({ target, n: (f?.n ?? 0) + 1 })))
      .catch((e: unknown) => {
        setGhFlow(null);
        setGhErr(libErrorText(t, e));
      });
  };
  const submit = (refresh: boolean) => setReq((r) => ({ text: text.trim(), refresh, n: r.n + 1 }));
  const commitStars = () => {
    if (stars === null) return;
    const n = Math.max(0, Math.floor(Number(stars) || 0));
    setStars(null);
    if (n !== minStars) {
      void setLibConfig({ minStars: n })
        .then(() => submit(false))
        .catch((e: unknown) => toast.error(errMsg(e)));
    }
  };

  return (
    <section className="skills" aria-label={t("skillsLib.title")} data-testid="skills-view">
      <header className="skills-head">
        <h1 className="mission-title">
          <Library size={20} aria-hidden="true" /> {t("skillsLib.title")}
        </h1>
        <div className="skills-tabs" role="tablist">
          <button type="button" role="tab" aria-selected={view === "explore"} data-testid="skills-view-explore" onClick={() => setView("explore")}>
            {t("skillsLib.explore")}
          </button>
          <button type="button" role="tab" aria-selected={view === "packs"} data-testid="skills-view-packs" onClick={() => setView("packs")}>
            {t("packs.tab")}
          </button>
          <button type="button" role="tab" aria-selected={view === "installed"} data-testid="skills-view-installed" onClick={() => setView("installed")}>
            {t("skillsLib.installedTab", { count: installed.length })}
          </button>
        </div>
      </header>

      {view === "packs" ? (
        <SkillPacks currentProjectId={currentProjectId} />
      ) : view === "installed" ? (
        <div className="skills-installed">
          {installed.length === 0 ? (
            <p className="muted">{t("skillsLib.noneInstalled")}</p>
          ) : (
            installed.map((s) => <InstalledCard key={`${s.owner}/${s.repo}/${s.skill}`} s={s} />)
          )}
        </div>
      ) : !enabled ? (
        <div className="skills-optin" data-testid="skills-optin">
          <h2 className="usage-h">{t("skillsLib.optInTitle")}</h2>
          <p className="muted">{t("skillsLib.optInText")}</p>
          <SkillsLibSettings />
        </div>
      ) : (
        <>
          <details className="skills-fold" open={ghErr !== "" || ghFlow !== null}>
            <summary>{t("skillsLib.addFromUrl")}</summary>
          <form
            className="skills-github"
            data-testid="skills-github"
            onSubmit={(e) => {
              e.preventDefault();
              submitGh();
            }}
          >
            <label className="field skills-github-text">
              <span>{t("skillsLib.github")}</span>
              <input
                type="text"
                value={gh}
                spellCheck={false}
                autoComplete="off"
                placeholder={t("skillsLib.githubPlaceholder")}
                data-testid="skills-github-input"
                onChange={(e) => setGh(e.target.value)}
              />
            </label>
            <button type="submit" className="btn btn--primary" disabled={gh.trim() === ""} data-testid="skills-github-btn">
              <Download size={14} aria-hidden="true" /> {t("skillsLib.installShort")}
            </button>
          </form>
          </details>
          {ghErr !== "" && (
            <p role="alert" className="alert" data-testid="skills-github-error">
              {ghErr}
            </p>
          )}
          {ghFlow !== null && (
            <SkillInstall
              key={ghFlow.n}
              target={ghFlow.target}
              currentProjectId={currentProjectId}
              onClose={() => setGhFlow(null)}
            />
          )}
          <form
            className="skills-search"
            onSubmit={(e) => {
              e.preventDefault();
              submit(false);
            }}
          >
            <label className="field skills-search-text">
              <span>{t("skillsLib.search")}</span>
              <input
                type="search"
                value={text}
                placeholder={t("skillsLib.searchPlaceholder")}
                data-testid="skills-search-input"
                onChange={(e) => setText(e.target.value)}
              />
            </label>
            <button type="submit" className="btn btn--soft" data-testid="skills-search-btn">
              <Search size={14} aria-hidden="true" /> {t("skillsLib.searchBtn")}
            </button>
            <button type="button" className="btn btn--ghost" onClick={() => submit(true)} title={t("skillsLib.refresh")}>
              <RefreshCw size={14} aria-hidden="true" />
              <span className="sr-only">{t("skillsLib.refresh")}</span>
            </button>
          </form>
          <details className="skills-fold">
            <summary>{t("skillsLib.filters")}</summary>
            <div className="skills-search">
            <label className="field field--narrow">
              <span>{t("skillsLib.minStars")}</span>
              <input
                type="number"
                min={0}
                value={stars ?? String(minStars)}
                data-testid="skills-min-stars"
                onChange={(e) => setStars(e.target.value)}
                onBlur={commitStars}
                onKeyDown={(e) => {
                  if (e.key === "Enter") {
                    e.preventDefault();
                    commitStars();
                  }
                }}
              />
            </label>
            <label className="field field--narrow">
              <span>{t("skillsLib.sort")}</span>
              <select value={sort} data-testid="skills-sort" onChange={(e) => setSort(e.target.value as Sort)}>
                <option value="stars">{t("skillsLib.sortStars")}</option>
                <option value="updated">{t("skillsLib.sortUpdated")}</option>
                <option value="name">{t("skillsLib.sortName")}</option>
              </select>
            </label>
            </div>
          </details>
          <div className="seg" role="group" aria-label={t("skillsLib.filters")}>
            {(["all", "active"] as const).map((f) => (
              <button key={f} type="button" aria-pressed={filter === f} data-testid={`skills-filter-${f}`} onClick={() => setFilter(f)}>
                {t(`skillsLib.filter.${f}`)}
              </button>
            ))}
          </div>
          {res.error !== "" && res.n === req.n && (
            <p role="alert" className="alert" data-testid="skills-error">
              {res.error}
            </p>
          )}
          {res.n === req.n && res.data !== null && (
            <p className="muted small" data-testid="skills-meta">
              {t("skillsLib.count", { count: repos.length })} ·{" "}
              {res.data.stale
                ? t("skillsLib.stale")
                : t(res.data.fromCache ? "skillsLib.fromCache" : "skillsLib.fresh", {
                    date: new Date(res.data.fetchedAt * 1000).toLocaleString(),
                  })}
            </p>
          )}
          <div className="skills-grid">
            <ul className="skills-list" data-testid="skills-list" aria-busy={loading}>
              {loading && <li className="muted small">{t("skillsLib.loading")}</li>}
              {!loading && repos.length === 0 && res.error === "" && (
                <li className="muted small">{t("skillsLib.noRepos")}</li>
              )}
              {repos.map((r) => {
                const mine = installed.filter((i) => i.owner === r.owner && i.repo === r.name);
                const state = mine.some((i) => i.activeGlobal || i.activeProjects.length > 0)
                  ? "active"
                  : mine.length > 0
                    ? "installed"
                    : "none";
                return (
                  <li
                    key={r.fullName}
                    className="skills-repo-item"
                    {...ctxProps(() => [
                      ...(state === "none" ? [{ id: "install", label: t("ctx.install"), onSelect: () => setCardFlow(r.fullName) }] : []),
                      { id: "github", label: t("ctx.openGithub"), onSelect: () => void openUrl(`https://github.com/${r.fullName}`) },
                      { id: "copy", label: t("ctx.copyRepo"), onSelect: () => void navigator.clipboard.writeText(r.fullName) },
                    ])}
                  >
                    <button
                      type="button"
                      className="skills-repo"
                      aria-current={r.fullName === selected}
                      data-testid="skills-repo"
                      data-repo={r.fullName}
                      onClick={() => setSelected(r.fullName)}
                    >
                      <span className="skills-repo-name mono">{r.fullName}</span>
                      <span className="skills-repo-desc small">{r.description === "" ? t("skillsLib.noDescription") : r.description}</span>
                      <span className="muted small skills-repo-meta">
                        <span className="skills-stars" data-testid="skills-repo-stars">
                          <Star size={12} aria-hidden="true" /> {r.stars.toLocaleString()}
                        </span>
                        {" · "}
                        {t("skillsLib.updated", { date: fmtDate(r.updatedAt) })}
                      </span>
                    </button>
                    <div className="skills-repo-actions" data-testid="skills-repo-actions" data-state={state}>
                      {state === "none" ? (
                        <button
                          type="button"
                          className="btn btn--soft btn--sm"
                          disabled={cardFlow === r.fullName}
                          data-testid="skills-card-install"
                          onClick={() => setCardFlow(r.fullName)}
                        >
                          <Download size={14} aria-hidden="true" /> {t("skillsLib.installShort")}
                        </button>
                      ) : (
                        <span className="tag tag--live" data-testid="skills-card-state">
                          <Check size={12} aria-hidden="true" />{" "}
                          {state === "active"
                            ? t("skillsLib.stateActiveCount", { count: mine.length })
                            : t("skillsLib.stateInstalledCount", { count: mine.length })}
                        </span>
                      )}
                    </div>
                    {cardFlow === r.fullName && (
                      <SkillInstall
                        target={{ owner: r.owner, repo: r.name, gitRef: "HEAD", path: "" }}
                        currentProjectId={currentProjectId}
                        onClose={() => setCardFlow(null)}
                      />
                    )}
                  </li>
                );
              })}
            </ul>
            {repo === null ? (
              <div className="skills-detail skills-detail--empty muted">{t("skillsLib.pick")}</div>
            ) : (
              <RepoDetailPane key={repo.fullName} repo={repo} currentProjectId={currentProjectId} />
            )}
          </div>
          <details className="skills-settings-fold">
            <summary>{t("skillsLib.settings.title")}</summary>
            <SkillsLibSettings />
          </details>
        </>
      )}
    </section>
  );
}

export default Skills;
