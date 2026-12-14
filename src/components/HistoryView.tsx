import { useEffect, useMemo, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { useTranslation } from "react-i18next";
import { fetchHistory, type HistoryEntry } from "../hooks/history";
import { clisRes } from "../hooks/data";
import { useShares } from "../hooks/share";
import { formatDateTime, formatDuration, formatTokens } from "../format";
import CostShare from "./CostShare";
import { ctxProps } from "./ContextMenu";
import { copyAction } from "../hooks/ctxActions";
import RoleBadge from "./RoleBadge";
import type { Role } from "../hooks/profiles";
import { copyDiagnostic } from "../hooks/diagnostic";
import { errMsg } from "../hooks/resource";
import { useToast } from "../hooks/useToast";

export type Period = "today" | "week" | "all";

const DAY = 24 * 3600 * 1000;

/** Début de période en ms (`null` : tout). */
export const periodStart = (p: Period, now: number = Date.now()): number | null => {
  if (p === "all") return null;
  if (p === "week") return now - 7 * DAY;
  const d = new Date(now);
  d.setHours(0, 0, 0, 0);
  return d.getTime();
};

interface TreeRow {
  entry: HistoryEntry;
  depth: number;
}

/** Aplatit les arbres : racines (demandes) par date, puis descendants (enfants, relecteurs). */
function flatten(entries: HistoryEntry[]): TreeRow[] {
  const ids = new Set(entries.map((e) => e.agentId));
  const up = (e: HistoryEntry): number | null => {
    const p = e.parentAgentId ?? e.reviewOf;
    return p !== null && ids.has(p) ? p : null;
  };
  const kids = new Map<number, HistoryEntry[]>();
  const roots: HistoryEntry[] = [];
  for (const e of entries) {
    const p = up(e);
    if (p === null) roots.push(e);
    else kids.set(p, [...(kids.get(p) ?? []), e]);
  }
  const out: TreeRow[] = [];
  const walk = (e: HistoryEntry, depth: number, seen: Set<number>) => {
    if (seen.has(e.agentId)) return;
    seen.add(e.agentId);
    out.push({ entry: e, depth });
    for (const k of kids.get(e.agentId) ?? []) walk(k, depth + 1, seen);
  };
  for (const r of roots) walk(r, 0, new Set());
  return out;
}

function Detail({ e, nameOf, cliName, now }: { e: HistoryEntry; nameOf: (id: number) => string; cliName: string; now: number }) {
  const { t, i18n } = useTranslation();
  const usd = e.costPartial ? 0 : e.costUsd;
  const share = useShares(usd > 0 ? [{ key: "h", cliId: e.cliId, projectId: e.projectId, usd }] : []).get("h");
  const end = e.endedAt ?? now;
  return (
    <dl className="hist-detail" data-testid={`hist-detail-${e.agentId}`}>
      <dt>{t("history.detail.result")}</dt>
      <dd>{t(`history.outcome.${e.outcome}`)}</dd>
      <dt>{t("history.detail.cost")}</dt>
      <dd className="mono">
        {e.tokens > 0 ? `${t("history.tokens", { value: formatTokens(e.tokens, i18n.language) })} · ` : ""}
        {usd > 0 ? <CostShare usd={usd} share={share} /> : t("usage.none")}
      </dd>
      <dt>{t("history.detail.origin")}</dt>
      <dd>
        {t(`history.origin.${e.origin}`)}
        {e.parentAgentId !== null && ` · ${t("history.detail.parent", { name: nameOf(e.parentAgentId) })}`}
        {e.reviewOf !== null && ` · ${t("history.detail.review", { name: nameOf(e.reviewOf) })}`}
      </dd>
      <dt>{t("history.detail.cli")}</dt>
      <dd>{[cliName, e.model].filter((x) => x !== "" && x !== null).join(" · ")}</dd>
      <dt>{t("history.detail.created")}</dt>
      <dd>{formatDateTime(e.createdAt, i18n.language)}</dd>
      <dt>{t("history.detail.duration")}</dt>
      <dd>{formatDuration(Math.max(0, end - e.createdAt))}</dd>
    </dl>
  );
}

/** Historique : arbres de filiation par demande, agents passés atténués, frise de durée. */
function HistoryView({ projectId, onOpenAgent }: { projectId: number; onOpenAgent?: (agentId: number) => void }) {
  const { t } = useTranslation();
  const toast = useToast();
  const [period, setPeriod] = useState<Period>("all");
  const [entries, setEntries] = useState<HistoryEntry[] | null>(null);
  const [failed, setFailed] = useState(false);
  const [now, setNow] = useState<number>(0);
  const [open, setOpen] = useState<number | null>(null);
  const clis = clisRes.use("all").data;
  useEffect(() => {
    let off = false;
    const load = () =>
      fetchHistory(projectId, periodStart(period))
        .then((e) => {
          if (!off) {
            setEntries(e);
            setNow(Date.now());
            setFailed(false);
          }
        })
        .catch(() => {
          if (!off) setFailed(true);
        });
    void load();
    const un = listen("sessions-changed", () => void load());
    return () => {
      off = true;
      void un.then((f) => f());
    };
  }, [projectId, period]);

  const rows = useMemo(() => flatten(entries ?? []), [entries]);
  const span = useMemo(() => {
    const list = entries ?? [];
    const lo = Math.min(...list.map((e) => e.createdAt), now);
    const hi = Math.max(...list.map((e) => e.endedAt ?? now), lo + 1);
    return { lo, hi };
  }, [entries, now]);
  const nameOf = (id: number): string => entries?.find((e) => e.agentId === id)?.name ?? `#${id}`;
  const cliName = (id: string | null): string => (id === null ? t("activity.shell") : (clis?.find((c) => c.id === id)?.name ?? id));

  return (
    <div className="hist" data-testid="history-view">
      <div className="hist-bar" role="group" aria-label={t("history.period")}>
        {(["today", "week", "all"] as const).map((p) => (
          <button key={p} type="button" className="btn btn--sm" aria-pressed={period === p} data-testid={`hist-period-${p}`} onClick={() => setPeriod(p)}>
            {t(`history.${p}`)}
          </button>
        ))}
        <span className="muted small hist-legend">{t("history.timeline")}</span>
        <button
          type="button"
          className="btn btn--sm hist-report"
          data-testid="hist-copy-report"
          onClick={() =>
            void copyDiagnostic(projectId, "last_request")
              .then(() => toast.success(t("diagnostic.copied")))
              .catch((e: unknown) => toast.error(`${t("diagnostic.failed")} : ${errMsg(e)}`))
          }
        >
          {t("diagnostic.lastRequest")}
        </button>
      </div>
      {failed && <p role="alert" className="alert">{t("history.loadFailed")}</p>}
      {entries !== null && rows.length === 0 && <p className="muted">{t("history.empty")}</p>}
      <ul className="hist-list">
        {rows.map(({ entry: e, depth }) => {
          const end = e.endedAt ?? span.hi;
          const left = ((e.createdAt - span.lo) / (span.hi - span.lo)) * 100;
          const width = Math.max(1.5, ((end - e.createdAt) / (span.hi - span.lo)) * 100);
          return (
            <li
              key={e.agentId}
              className={`hist-row${e.archived ? " hist-row--past" : ""}`}
              data-testid={`hist-${e.agentId}`}
              data-archived={e.archived}
              {...ctxProps(() => [
                { id: "expand", label: t("ctx.expand"), onSelect: () => setOpen(open === e.agentId ? null : e.agentId) },
                ...(!e.archived && onOpenAgent !== undefined
                  ? [{ id: "open-agent", label: t("ctx.openAgent"), onSelect: () => onOpenAgent(e.agentId) }]
                  : []),
                { id: "copy-name", label: t("ctx.copyName"), onSelect: copyAction(t, toast, e.name) },
              ])}
            >
              <button
                type="button"
                className="hist-main"
                aria-expanded={open === e.agentId}
                onClick={() => setOpen(open === e.agentId ? null : e.agentId)}
              >
                <span className="hist-who" style={{ paddingLeft: depth * 22 }}>
                  <span className={`dot dot--${e.outcome === "failed" ? "failed" : e.outcome === "running" ? "running" : e.outcome === "stopped" ? "interrupted" : "ok"}`} aria-hidden="true" />
                  <strong className="hist-name" title={e.name}>{e.name}</strong>
                </span>
                <span className="hist-cell">{e.role !== null && <RoleBadge role={e.role as Role} />}</span>
                <span className="hist-cell"><span className="tag">{t(`history.origin.${e.origin}`)}</span></span>
                <span className="hist-cell muted small">
                  {t(`history.outcome.${e.outcome}`)}
                  {e.archived && <span className="tag">{t("history.removed")}</span>}
                </span>
                <span className="hist-track" aria-hidden="true">
                  <span className="hist-bar-fill" style={{ left: `${left}%`, width: `${Math.min(width, 100 - left)}%` }} />
                </span>
                <span className="mono small muted hist-dur">{formatDuration(Math.max(0, end - e.createdAt))}</span>
              </button>
              {open === e.agentId && <Detail e={e} nameOf={nameOf} cliName={cliName(e.cliId)} now={now} />}
            </li>
          );
        })}
      </ul>
    </div>
  );
}

export default HistoryView;
