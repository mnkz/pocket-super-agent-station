import { useEffect, useRef, useState, type ReactNode } from "react";
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { useTranslation } from "react-i18next";
import {
  Bot,
  Coins,
  Columns3,
  FolderGit2,
  FolderPlus,
  GitCommitHorizontal,
  HardDrive,
  LayoutDashboard,
  Loader2,
  Sigma,
  type LucideIcon,
} from "lucide-react";
import { formatBytes, formatTokens, formatUsd } from "../format";
import { dashboardRes, type DashboardRange, type Dashboard as DashboardData, type DayPoint } from "../hooks/dashboard";
import { clisRes, projectsRes, type Project } from "../hooks/data";
import { demoRes } from "../hooks/demo";
import { diskRes } from "../hooks/disk";
import { errMsg } from "../hooks/resource";
import { useToast } from "../hooks/useToast";
import { useTodayShare } from "../hooks/share";
import { TodayCost } from "./CostShare";
import NightReports from "./NightReports";
import QuotaGauges, { quotaEntries } from "./QuotaGauges";

interface Props {
  onOpenProject: (project: Project) => void;
  onOpenClis: () => void;
}

const RANGES: readonly DashboardRange[] = ["7d", "30d"];
const CHART_H = 192;
const PAD = { left: 44, right: 8, top: 8, bottom: 24 };

/** Plafond « rond » (1, 2 ou 5 × 10^n) pour l'axe vertical. */
function niceMax(v: number): number {
  if (v <= 0) return 1;
  const p = 10 ** Math.floor(Math.log10(v));
  const n = v / p;
  return (n <= 1 ? 1 : n <= 2 ? 2 : n <= 5 ? 5 : 10) * p;
}

function parseDay(day: string): Date {
  const [y = 1970, m = 1, d = 1] = day.split("-").map(Number);
  return new Date(y, m - 1, d);
}

interface TileProps {
  icon: LucideIcon;
  label: string;
  value: ReactNode;
  hint?: string;
}

function Tile({ icon: Icon, label, value, hint }: TileProps) {
  return (
    <div className="dash-tile">
      <span className="dash-tile-label small">
        <Icon size={14} aria-hidden="true" />
        {label}
      </span>
      <strong className="dash-num">{value}</strong>
      <span className="dash-hint small muted">{hint ?? " "}</span>
    </div>
  );
}

interface ChartProps {
  daily: readonly DayPoint[];
  cliIds: readonly string[];
  cliName: (id: string) => string;
  lng: string;
}

function TokensChart({ daily, cliIds, cliName, lng }: ChartProps) {
  const { t } = useTranslation();
  const host = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState<number>(640);
  const [hover, setHover] = useState<number | null>(null);

  useEffect(() => {
    const el = host.current;
    if (el === null) return;
    const ro = new ResizeObserver(() => setWidth(Math.max(240, el.clientWidth)));
    ro.observe(el);
    setWidth(Math.max(240, el.clientWidth));
    return () => ro.disconnect();
  }, []);

  const innerW = width - PAD.left - PAD.right;
  const innerH = CHART_H - PAD.top - PAD.bottom;
  const max = niceMax(Math.max(0, ...daily.map((d) => d.tokens)));
  const band = innerW / Math.max(1, daily.length);
  const barW = Math.max(4, Math.min(band * 0.64, 32));
  const y = (v: number) => PAD.top + innerH - (v / max) * innerH;
  const dayFmt = new Intl.DateTimeFormat(lng, { day: "numeric", month: "short" });
  const step = daily.length > 14 ? 7 : 1;
  const total = daily.reduce((s, d) => s + d.tokens, 0);
  const hovered = hover === null ? undefined : daily[hover];
  const tipLeft = hover === null ? 0 : PAD.left + band * (hover + 0.5);

  return (
    <div className="dash-chart" ref={host}>
      <svg width={width} height={CHART_H} role="img" aria-label={t("dashboard.chart.label")}>
        {[0, 0.5, 1].map((f) => (
          <g key={f}>
            <line className="dash-grid" x1={PAD.left} x2={width - PAD.right} y1={y(max * f)} y2={y(max * f)} />
            <text className="dash-axis" x={PAD.left - 8} y={y(max * f) + 4} textAnchor="end">
              {formatTokens(max * f, lng)}
            </text>
          </g>
        ))}
        {daily.map((d, i) => {
          const x = PAD.left + band * i + (band - barW) / 2;
          let acc = 0;
          return (
            <g key={d.day} className={hover === i ? "dash-col dash-col--hover" : "dash-col"}>
              {cliIds.map((cli, ci) => {
                const v = d.byCli[cli] ?? 0;
                if (v <= 0) return null;
                const top = y(acc + v);
                const h = y(acc) - top;
                acc += v;
                return <rect key={cli} className={`dash-seg dash-seg--${Math.min(ci, 3)}`} x={x} y={top} width={barW} height={Math.max(1, h)} rx={2} />;
              })}
              {(daily.length - 1 - i) % step === 0 ? (
                <text className="dash-axis" x={x + barW / 2} y={CHART_H - 6} textAnchor="middle">
                  {dayFmt.format(parseDay(d.day))}
                </text>
              ) : null}
              <rect
                className="dash-hit"
                x={PAD.left + band * i}
                y={PAD.top}
                width={band}
                height={innerH + PAD.bottom}
                tabIndex={0}
                aria-label={`${dayFmt.format(parseDay(d.day))} : ${t("dashboard.chart.tokens", { value: formatTokens(d.tokens, lng) })}`}
                onMouseEnter={() => setHover(i)}
                onMouseLeave={() => setHover(null)}
                onFocus={() => setHover(i)}
                onBlur={() => setHover(null)}
              />
            </g>
          );
        })}
      </svg>
      {total === 0 && <p className="dash-chart-empty small muted">{t("dashboard.chart.empty")}</p>}
      {hovered !== undefined && (
        <div
          className="dash-tip small"
          role="status"
          style={tipLeft > width - 176 ? { right: width - tipLeft + 8 } : { left: tipLeft + 8 }}
        >
          <strong>{dayFmt.format(parseDay(hovered.day))}</strong>
          {cliIds
            .filter((c) => (hovered.byCli[c] ?? 0) > 0)
            .map((c) => (
              <span key={c} className="dash-tip-row">
                <span className={`dash-key dash-seg--${Math.min(cliIds.indexOf(c), 3)}`} />
                {cliName(c)}
                <span className="mono">{formatTokens(hovered.byCli[c] ?? 0, lng)}</span>
              </span>
            ))}
          <span className="dash-tip-row dash-tip-total">
            {t("dashboard.chart.total")}
            <span className="mono">
              {formatTokens(hovered.tokens, lng)} · {formatUsd(hovered.costUsd, lng)}
            </span>
          </span>
        </div>
      )}
    </div>
  );
}

function Skeleton() {
  const { t } = useTranslation();
  return (
    <div className="dash-body" role="status" aria-label={t("dashboard.loading")}>
      <div className="dash-tiles">
        {[0, 1, 2, 3, 4, 5].map((i) => (
          <span key={i} className="skeleton dash-skel-tile" />
        ))}
      </div>
      <span className="skeleton dash-skel-chart" />
      <div className="dash-cols">
        <span className="skeleton dash-skel-list" />
        <span className="skeleton dash-skel-list" />
      </div>
    </div>
  );
}

function Dashboard({ onOpenProject, onOpenClis }: Props) {
  const { t, i18n } = useTranslation();
  const lng = i18n.language;
  const toast = useToast();
  const [range, setRange] = useState<DashboardRange>("7d");
  const [adding, setAdding] = useState<boolean>(false);
  const state = dashboardRes.use(range);
  const clis = clisRes.use("all");
  const projects = projectsRes.use("all");
  const demoOn = demoRes.use("all").data?.active === true;
  const todayShare = useTodayShare(null);
  const data: DashboardData | undefined = state.data;
  // Le disque n'est jamais recalculé ici : si le cache est vide, on le demande une fois.
  const disk = diskRes.use(data !== undefined && data.diskBytes === null ? "all" : null);
  const reload = state.reload;

  useEffect(() => {
    void reload();
  }, [reload]);

  const add = async () => {
    if (adding) return;
    setAdding(true);
    try {
      const dir = await open({ directory: true, multiple: false, title: t("projects.pickTitle") });
      if (typeof dir !== "string") return;
      const p = await invoke<Project>("add_project", { path: dir });
      projectsRes.set("all", [...(projects.data ?? []), p]);
      toast.success(t("projects.added", { name: p.name }));
      onOpenProject(p);
    } catch (e) {
      toast.error(`${t("projects.addFailed")} : ${errMsg(e)}`);
    } finally {
      setAdding(false);
    }
  };

  const head = (
    <header className="dash-head">
      <h2 className="dash-title with-icon">
        <LayoutDashboard size={18} aria-hidden="true" />
        {t("dashboard.title")}
        {state.loading && data !== undefined && <Loader2 size={14} className="spin head-spin" aria-hidden="true" />}
      </h2>
      <div className="dash-actions">
        <button type="button" className="btn btn--soft" onClick={onOpenClis}>
          <Columns3 size={14} aria-hidden="true" />
          {t("usage.cli.link")}
        </button>
        <div className="seg" role="group" aria-label={t("dashboard.range")}>
          {RANGES.map((r) => (
            <button key={r} type="button" aria-pressed={range === r} onClick={() => setRange(r)}>
              {t(r === "7d" ? "dashboard.range7d" : "dashboard.range30d")}
            </button>
          ))}
        </div>
      </div>
    </header>
  );

  if (data === undefined) {
    return (
      <section className="dash" aria-label={t("dashboard.title")}>
        {head}
        {state.error !== "" && !state.loading ? (
          <div className="empty">
            <p role="alert" className="alert">{`${t("dashboard.failed")} : ${state.error}`}</p>
            <button type="button" className="btn btn--soft" onClick={() => void reload()}>
              {t("dashboard.retry")}
            </button>
          </div>
        ) : (
          <Skeleton />
        )}
      </section>
    );
  }

  if (data.projects === 0) {
    if (demoOn) {
      return (
        <section className="dash" aria-label={t("dashboard.title")}>
          {head}
          <p className="hint" data-testid="dash-demo-note">{t("dashboard.demoNote")}</p>
        </section>
      );
    }
    return (
      <section className="dash" aria-label={t("dashboard.title")}>
        {head}
        <div className="empty empty--big">
          <FolderGit2 size={32} aria-hidden="true" />
          <strong>{t("dashboard.empty.title")}</strong>
          <p>{t("dashboard.empty.hint")}</p>
          <button type="button" className="btn btn--primary" disabled={adding} onClick={() => void add()}>
            {adding ? <Loader2 size={14} className="spin" aria-hidden="true" /> : <FolderPlus size={14} aria-hidden="true" />}
            {adding ? t("projects.adding") : t("projects.add")}
          </button>
        </div>
      </section>
    );
  }

  const diskBytes = data.diskBytes ?? disk.data?.appBytes ?? null;
  const cliIds = data.byCli.map((c) => c.cliId);
  const cliName = (id: string): string => clis.data?.find((c) => c.id === id)?.name ?? id;
  const entries = quotaEntries(clis.data ?? [], data.quotas).filter((e) => e.quota.windows.length > 0);
  const topMax = Math.max(1, ...data.topProjects.map((p) => p.tokens));
  const partial = data.period.costPartial ? ` (${t("dashboard.tiles.costPartial")})` : "";

  return (
    <section className="dash" aria-label={t("dashboard.title")}>
      {head}
      <div className="dash-body">
        <NightReports />
        <div className="dash-tiles">
          <Tile icon={FolderGit2} label={t("dashboard.tiles.projects")} value={formatTokens(data.projects, lng)} />
          <Tile
            icon={Bot}
            label={t("dashboard.tiles.agents")}
            value={formatTokens(data.agentsRunning, lng)}
            hint={data.agentsTotal > 0 ? t("dashboard.tiles.agentsOf", { total: formatTokens(data.agentsTotal, lng) }) : undefined}
          />
          <Tile
            icon={GitCommitHorizontal}
            label={t("dashboard.tiles.commits")}
            value={formatTokens(data.commits.main + data.commits.agents, lng)}
            hint={t("dashboard.tiles.commitsHint", { agents: formatTokens(data.commits.agents, lng) })}
          />
          <Tile
            icon={Sigma}
            label={t("dashboard.tiles.tokens")}
            value={formatTokens(data.period.tokens, lng)}
            hint={t("dashboard.tiles.tokensHint", { value: formatTokens(data.today.tokens, lng) })}
          />
          <Tile
            icon={Coins}
            label={todayShare?.headline ? t("share.todayTile") : t("dashboard.tiles.cost")}
            value={
              todayShare?.headline ? (
                <TodayCost usd={data.today.costUsd} today={todayShare} testId="dash-today-cost" />
              ) : (
                formatUsd(data.period.costUsd, lng)
              )
            }
            hint={
              todayShare?.headline
                ? `${t("share.todayTileHint", { period: formatUsd(data.period.costUsd, lng), today: formatUsd(data.today.costUsd, lng) })}${partial}`
                : `${t("dashboard.tiles.costHint", { value: formatUsd(data.today.costUsd, lng) })}${partial}`
            }
          />
          <Tile
            icon={HardDrive}
            label={t("dashboard.tiles.disk")}
            value={diskBytes === null ? "…" : formatBytes(diskBytes, lng)}
            hint={diskBytes === null ? t("dashboard.tiles.diskPending") : undefined}
          />
        </div>

        <div className="dash-card">
          <div className="dash-card-head">
            <h3 className="usage-h">{t("dashboard.chart.title")}</h3>
            <ul className="dash-legend small">
              {cliIds.map((c, i) => (
                <li key={c}>
                  <span className={`dash-key dash-seg--${Math.min(i, 3)}`} />
                  {cliName(c)}
                </li>
              ))}
            </ul>
          </div>
          <TokensChart daily={data.daily} cliIds={cliIds} cliName={cliName} lng={lng} />
        </div>

        <div className="dash-cols">
          <div className="dash-card">
            <h3 className="usage-h">{t("dashboard.top.title")}</h3>
            {data.topProjects.length === 0 ? (
              <p className="small muted">{t("dashboard.top.empty")}</p>
            ) : (
              <ol className="dash-top">
                {data.topProjects.map((p) => (
                  <li key={p.projectId}>
                    <button
                      type="button"
                      className="dash-top-btn"
                      aria-label={t("dashboard.top.open", { name: p.name })}
                      onClick={() => {
                        const proj = projectsRes.peek("all").data?.find((x) => x.id === p.projectId);
                        if (proj !== undefined) onOpenProject(proj);
                      }}
                    >
                      <span className="dash-top-row">
                        <span className="dash-top-name">{p.name}</span>
                        <span className="mono small">{formatUsd(p.costUsd, lng)}</span>
                      </span>
                      <span className="dash-top-track">
                        <span className="dash-top-fill" style={{ width: `${Math.max(2, (p.tokens / topMax) * 100)}%` }} />
                      </span>
                      <span className="small muted">
                        {t("dashboard.top.meta", { tokens: formatTokens(p.tokens, lng), commits: formatTokens(p.commits, lng) })}
                      </span>
                    </button>
                  </li>
                ))}
              </ol>
            )}
          </div>
          <div className="dash-card">
            <h3 className="usage-h">{t("dashboard.quotas.title")}</h3>
            {entries.length === 0 ? (
              <p className="small muted">{t("dashboard.quotas.empty")}</p>
            ) : (
              entries.map(({ cli, quota }) => (
                <div key={cli.id} className="usage-quota">
                  <h4 className="usage-h">{cli.name}</h4>
                  <QuotaGauges cliName={cli.name} quota={quota} />
                </div>
              ))
            )}
          </div>
        </div>
      </div>
    </section>
  );
}

export default Dashboard;
