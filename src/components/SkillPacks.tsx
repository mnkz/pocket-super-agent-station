import { useState, type ReactElement } from "react";
import { ask } from "@tauri-apps/plugin-dialog";
import { openUrl } from "@tauri-apps/plugin-opener";
import { useTranslation } from "react-i18next";
import {
  BookOpen,
  Download,
  ExternalLink,
  Gamepad2,
  ListChecks,
  Megaphone,
  PackageCheck,
  Palette,
  ScanSearch,
  ShieldAlert,
  ShieldCheck,
  Star,
  TriangleAlert,
} from "lucide-react";
import { formatDay } from "../format";
import InfoTip from "./InfoTip";
import { errMsg } from "../hooks/resource";
import { useToast } from "../hooks/useToast";
import { projectsRes } from "../hooks/data";
import { libErrorText } from "./libErrorText";
import {
  activateSkill,
  exclusionError,
  installPack,
  libConfigRes,
  packsRes,
  recommendedRes,
  setLibConfig,
  setRecommended,
  type ComboInfo,
  type PackCatalog,
  type PackInfo,
  type PackInstallReport,
  type Scope,
} from "../hooks/skills";

const CATEGORY_ICONS: Record<string, ReactElement> = {
  spec: <ListChecks size={16} aria-hidden="true" />,
  design: <Palette size={16} aria-hidden="true" />,
  game3d: <Gamepad2 size={16} aria-hidden="true" />,
  review: <ScanSearch size={16} aria-hidden="true" />,
  security: <ShieldCheck size={16} aria-hidden="true" />,
  marketing: <Megaphone size={16} aria-hidden="true" />,
  docs: <BookOpen size={16} aria-hidden="true" />,
};

/**
 * Installation d'un pack ou d'un combo en un clic : demande l'activation de la
 * bibliothèque en ligne si besoin, propose le remplacement en cas d'exclusion,
 * confirme les skills à risque élevé (audit obligatoire côté Rust) et résume.
 */
export function usePackInstaller(): {
  busy: string | null;
  run: (packOrCombo: string, label: string, scope: Scope, projectId: number | null) => Promise<void>;
} {
  const { t, i18n } = useTranslation();
  const toast = useToast();
  const lang = i18n.language.startsWith("fr") ? "fr" : "en";
  const catalog = packsRes.use(lang).data;
  const cfg = libConfigRes.use("all").data;
  const [busy, setBusy] = useState<string | null>(null);

  const packName = (id: string): string => catalog?.packs.find((p) => p.id === id)?.name ?? id;

  const run = async (packOrCombo: string, label: string, scope: Scope, projectId: number | null) => {
    if (busy !== null) return;
    setBusy(packOrCombo);
    try {
      if (cfg?.enabled !== true) {
        if (!(await ask(t("packs.enablePrompt"), { kind: "warning" }))) return;
        await setLibConfig({ enabled: true });
        await Promise.all([packsRes.reload("fr"), packsRes.reload("en")]);
      }
      let report: PackInstallReport | null = null;
      let replace = false;
      while (report === null) {
        try {
          report = await installPack({ packOrCombo, scope, projectId, replace, confirmHigh: false, agentsPointer: true });
        } catch (e) {
          const x = exclusionError(e);
          if (x === null || replace) throw e;
          const rule = catalog?.rules.find((r) => r.id === x.rule);
          const message = t("packs.replaceConfirm", {
            rule: rule?.message ?? t("packs.err.exclusion"),
            active: x.active.map(packName).join(", "),
            wanted: packName(x.wanted),
          });
          if (!(await ask(message, { kind: "warning" }))) return;
          replace = true;
        }
      }
      const skills = report.packs.flatMap((p) => p.skills.map((s) => ({ pack: p.pack, ...s })));
      const high = skills.filter((s) => s.status === "highRisk");
      let activated = skills.filter((s) => s.status === "activated").length;
      if (high.length > 0) {
        const names = high.map((s) => s.name).join(", ");
        if (await ask(t("packs.confirmHigh", { names }), { kind: "warning" })) {
          for (const s of high) {
            const repo = catalog?.packs.find((p) => p.id === s.pack)?.repo.split("/");
            if (repo === undefined) continue;
            try {
              await activateSkill({
                owner: repo[0] ?? "",
                repo: repo[1] ?? "",
                skill: s.name,
                scope,
                projectId,
                confirmHigh: true,
                agentsPointer: true,
              });
              activated += 1;
            } catch (e) {
              toast.error(`${s.name} : ${libErrorText(t, e)}`);
            }
          }
        }
      }
      for (const p of report.packs) {
        if (p.error !== null) toast.error(`${packName(p.pack)} : ${libErrorText(t, p.error)}`);
      }
      const missing = skills.filter((s) => s.status === "missing").length;
      const failed = skills.filter((s) => s.status === "error");
      if (failed.length > 0) {
        toast.error(failed.map((s) => `${s.name} : ${libErrorText(t, s.error ?? "")}`).join(" · "));
      }
      for (const id of report.warnings) {
        const rule = catalog?.rules.find((r) => r.id === id);
        if (rule !== undefined) toast.info(rule.message);
      }
      if (report.replaced.length > 0) {
        toast.info(t("packs.replacedInfo", { names: report.replaced.map(packName).join(", ") }));
      }
      if (activated > 0) {
        toast.success(t("packs.installedOk", { name: label, count: activated, missing }));
      }
    } catch (e) {
      toast.error(`${t("skillsLib.installFailed")} : ${libErrorText(t, e)}`);
    } finally {
      setBusy(null);
    }
  };

  return { busy, run };
}

const GLOBAL = "global";

function PackCard({
  pack,
  target,
  onInstall,
  busy,
}: {
  pack: PackInfo;
  target: string;
  onInstall: () => void;
  busy: boolean;
}) {
  const { t } = useTranslation();
  const toast = useToast();
  const projects = projectsRes.use("all").data ?? [];
  const activeHere = target === GLOBAL ? pack.activeGlobal : pack.activeProjects.includes(Number(target));
  const where = [
    ...(pack.activeGlobal ? [t("skillsLib.activeGlobal")] : []),
    ...pack.activeProjects.map((id) => projects.find((p) => p.id === id)?.name ?? `#${id}`),
  ].join(", ");
  return (
    <article className="packs-card" data-testid={`pack-${pack.id}`} data-installed={pack.installedCount > 0}>
      <header className="packs-card-head">
        <strong>{pack.name}</strong>
        <span className="skills-stars" data-testid="pack-stars">
          <Star size={12} aria-hidden="true" /> {pack.stars.toLocaleString()}
        </span>
      </header>
      <p className="muted small mono">{pack.repo}</p>
      <p className="small">{pack.summary}</p>
      {pack.note !== null && <p className="muted small">{pack.note}</p>}
      <div className="packs-chips">
        <span className="tag" title={t("packs.license")}>
          {pack.license ?? t("packs.licenseUnknown")}
        </span>
        {pack.clis.map((c) => (
          <span key={c} className="tag">
            {c}
          </span>
        ))}
      </div>
      <p className="muted small">
        {t("packs.skillsList")} <span className="mono">{pack.skills.join(", ")}</span>
      </p>
      <div className="packs-card-foot">
        <button
          type="button"
          className="btn btn--ghost btn--sm"
          data-testid={`pack-source-${pack.id}`}
          onClick={() => void openUrl(pack.source.url).catch((e: unknown) => toast.error(errMsg(e)))}
        >
          <ExternalLink size={14} aria-hidden="true" /> {pack.source.label}
        </button>
        {activeHere ? (
          <span className="tag tag--live" data-testid="pack-active">
            <PackageCheck size={12} aria-hidden="true" /> {t("packs.activeHere")}
          </span>
        ) : (
          <button
            type="button"
            className="btn btn--soft btn--sm"
            disabled={busy}
            data-testid={`pack-install-${pack.id}`}
            onClick={onInstall}
          >
            <Download size={14} aria-hidden="true" /> {t("packs.install")}
          </button>
        )}
      </div>
      {where !== "" && (
        <p className="muted small" data-testid="pack-where">
          {t("packs.activeIn", { where })}
        </p>
      )}
    </article>
  );
}

function ComboCard({
  combo,
  catalog,
  onInstall,
  busy,
}: {
  combo: ComboInfo;
  catalog: PackCatalog;
  onInstall: () => void;
  busy: boolean;
}) {
  const { t } = useTranslation();
  const name = (id: string): string => catalog.packs.find((p) => p.id === id)?.name ?? id;
  return (
    <article className="packs-combo" data-testid={`combo-${combo.id}`}>
      <header className="packs-card-head">
        <strong>{combo.name}</strong>
        {combo.kind === "addon" && <span className="tag">{t("packs.addon")}</span>}
        {combo.singleEngine && (
          <span className="tag tag--warn" data-testid="combo-engine">
            {t("packs.singleEngine")}
          </span>
        )}
      </header>
      <p className="small">{combo.when}</p>
      <ol className="packs-steps">
        {combo.steps.map((s) => (
          <li key={s.pack}>
            <span className="packs-step-name">
              {name(s.pack)}
              {s.alternatives.length > 0 && (
                <span className="muted small">
                  {" "}
                  {t("packs.or")} {s.alternatives.map(name).join(", ")}
                </span>
              )}
              {s.optional && <span className="tag"> {t("packs.optional")}</span>}
            </span>
            <span className="muted small">{s.role}</span>
          </li>
        ))}
      </ol>
      <button
        type="button"
        className="btn btn--primary btn--sm"
        disabled={busy}
        data-testid={`combo-install-${combo.id}`}
        onClick={onInstall}
      >
        <Download size={14} aria-hidden="true" /> {t("packs.installCombo")}
      </button>
    </article>
  );
}

/** Pack « Recommandé » : leviers intégrés, un seul interrupteur, justification mesurée en infobulle. */
function RecommendedCard() {
  const { t, i18n } = useTranslation();
  const toast = useToast();
  const st = recommendedRes.use("all");
  const [busy, setBusy] = useState<boolean>(false);
  const data = st.data;
  if (data === undefined) return null;
  const { pack, enabled } = data;

  const toggle = async (next: boolean) => {
    if (busy) return;
    setBusy(true);
    try {
      if (next && pack.needsDownloadConfirm) {
        const names = pack.extraSkills.map((s) => `${s.repo}/${s.skill}`).join(", ");
        if (!(await ask(t("recommended.confirmDownload", { names }), { kind: "warning" }))) return;
      }
      await setRecommended(next);
    } catch (e) {
      toast.error(errMsg(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <article className="packs-card packs-recommended" data-testid="pack-recommended" data-enabled={enabled}>
      <header className="packs-card-head">
        <strong>{t("recommended.title")}</strong>
        <span className="packs-reco-tools">
          <span className="tag">{t("recommended.builtin")}</span>
          <InfoTip label={t("recommended.infoLabel")} testId="recommended-info">
            {pack.proofs.map((p) => (
              <p key={p.suite} data-testid="recommended-tip">
                {t("recommended.why", {
                  suite: t(`recommended.suite.${p.suite}`, { tasks: p.tasks }),
                  pct: Math.abs(p.costVsBaselinePct),
                  ok: p.successOk,
                  total: p.successTotal,
                  date: formatDay(p.measuredOn, i18n.language),
                })}
              </p>
            ))}
            <ul>
              {pack.levers.map((l) => (
                <li key={l}>{t(`recommended.lever.${l}`)}</li>
              ))}
              {pack.extraSkills.map((s) => (
                <li key={`${s.repo}/${s.skill}`} className="mono">
                  {s.repo}/{s.skill}
                </li>
              ))}
            </ul>
          </InfoTip>
          <label className="switch">
            <input
              type="checkbox"
              role="switch"
              checked={enabled}
              disabled={busy}
              data-testid="recommended-switch"
              aria-label={t("recommended.switchLabel")}
              onChange={(e) => void toggle(e.target.checked)}
            />
            <span className="switch-track" aria-hidden="true" />
          </label>
        </span>
      </header>
      <p className="small">{t("recommended.summary")}</p>
      <ul className="packs-reco-levers small muted">
        {pack.levers.map((l) => (
          <li key={l}>{t(`recommended.lever.${l}`)}</li>
        ))}
      </ul>
      <details className="packs-evaluated" data-testid="recommended-evaluated">
        <summary className="small">{t("recommended.evaluated.title")}</summary>
        <ul className="small">
          {pack.evaluated.map((e) => (
            <li key={e.name}>
              <strong>{t(`recommended.evaluated.name.${e.name}`)}</strong>{" "}
              <span className="tag">{t(`recommended.evaluated.verdict.${e.verdict}`)}</span>
              <InfoTip label={t("recommended.evaluated.why", { name: t(`recommended.evaluated.name.${e.name}`) })}>
                <p>{t(`recommended.evaluated.reason.${e.reason}`)}</p>
                {e.measuredOn !== null && (
                  <p className="muted">
                    {t("recommended.evaluated.on", { date: formatDay(e.measuredOn, i18n.language) })}
                  </p>
                )}
              </InfoTip>
            </li>
          ))}
        </ul>
      </details>
      <p className="muted small">{enabled ? t("recommended.onNote") : t("recommended.offNote")}</p>
    </article>
  );
}

/** Onglet « Packs » : combos de skills et packs par catégorie (données embarquées, sans réseau). */
function SkillPacks({ currentProjectId = null }: { currentProjectId?: number | null }) {
  const { t, i18n } = useTranslation();
  const lang = i18n.language.startsWith("fr") ? "fr" : "en";
  const cat = packsRes.use(lang);
  const projects = projectsRes.use("all").data ?? [];
  const [picked, setPicked] = useState<string | null>(null);
  const installer = usePackInstaller();
  const catalog = cat.data;
  // Cible par défaut : le projet courant, sinon le premier projet, sinon global.
  const defaultProject = projects.find((p) => p.id === currentProjectId) ?? projects[0];
  const target = picked ?? (defaultProject !== undefined ? String(defaultProject.id) : GLOBAL);
  const scope: Scope = target === GLOBAL ? "global" : "project";
  const projectId = target === GLOBAL ? null : Number(target);

  if (catalog === undefined) {
    return (
      <p className={cat.error === "" ? "muted small" : "alert"} role={cat.error === "" ? undefined : "alert"}>
        {cat.error === "" ? t("skillsLib.loading") : cat.error}
      </p>
    );
  }
  const install = (id: string, label: string) => void installer.run(id, label, scope, projectId);

  return (
    <div className="packs" data-testid="skills-packs">
      <RecommendedCard />
      <details className="packs-advanced" data-testid="packs-advanced">
        <summary className="usage-h">{t("recommended.advanced")}</summary>
      <p className="muted small">{t("packs.intro", { date: catalog.curatedAt })}</p>
      {!catalog.onlineEnabled && (
        <p className="alert alert--warn small" data-testid="packs-offline">
          <ShieldAlert size={14} aria-hidden="true" /> {t("packs.offlineNote")}
        </p>
      )}
      <div className="packs-target">
        <label className="field field--narrow">
          <span>{t("packs.target")}</span>
          <select value={target} data-testid="packs-target" onChange={(e) => setPicked(e.target.value)}>
            <option value={GLOBAL}>{t("packs.targetGlobal")}</option>
            {projects.map((p) => (
              <option key={p.id} value={String(p.id)}>
                {p.name}
              </option>
            ))}
          </select>
        </label>
        {catalog.starsRefreshed && <span className="muted small">{t("packs.starsRefreshed")}</span>}
      </div>

      {catalog.cautions.length > 0 && (
        <ul className="packs-cautions" data-testid="packs-cautions">
          {catalog.cautions.map((c) => (
            <li key={c.id} className="small">
              <TriangleAlert size={14} aria-hidden="true" /> {c.text}
            </li>
          ))}
        </ul>
      )}

      <h2 className="usage-h">{t("packs.combos")}</h2>
      <div className="packs-grid" data-testid="packs-combos">
        {catalog.combos.map((c) => (
          <ComboCard
            key={c.id}
            combo={c}
            catalog={catalog}
            busy={installer.busy !== null}
            onInstall={() => install(c.id, c.name)}
          />
        ))}
      </div>

      {catalog.categories.map((cid) => {
        const packs = catalog.packs.filter((p) => p.category === cid);
        if (packs.length === 0) return null;
        return (
          <section key={cid} className="packs-category" data-testid={`packs-cat-${cid}`}>
            <h2 className="usage-h packs-cat-title">
              {CATEGORY_ICONS[cid]} {t(`packs.cat.${cid}` as "packs.cat.spec")}
            </h2>
            <div className="packs-grid">
              {packs.map((p) => (
                <PackCard
                  key={p.id}
                  pack={p}
                  target={target}
                  busy={installer.busy !== null}
                  onInstall={() => install(p.id, p.name)}
                />
              ))}
            </div>
          </section>
        );
      })}

      <h2 className="usage-h">{t("packs.rules")}</h2>
      <ul className="packs-rules" data-testid="packs-rules">
        {catalog.rules.map((r) => (
          <li key={r.id} className="small">
            <strong>{r.name}</strong> <span className="muted">{r.message}</span>
          </li>
        ))}
      </ul>
      </details>
    </div>
  );
}

export default SkillPacks;
