import { useEffect, useRef, useState } from "react";
import { categoryOfBlock, type SettingsCategoryId } from "./SettingsNav";
import VaultPanel from "./VaultPanel";
import SkillsLibSettings from "./SkillsLibSettings";
import AdaptersPanel from "./AdaptersPanel";
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { useTranslation } from "react-i18next";
import {
  Bell,
  FlaskConical,
  FolderOpen,
  Gauge,
  HardDrive,
  Info,
  Network,
  Loader2,
  LogOut,
  Play,
  Rocket,
  UserCog,
  SlidersHorizontal,
  SquareTerminal,
} from "lucide-react";
import {
  clisRes,
  launchable,
  projectsRes,
  settingsRes,
  updateSettings,
  type Budget,
  type BudgetUnit,
  type CliInfo,
  type LanguageSetting,
  type Notifications,
  type SettingsPatch,
  type UpdateStatus,
} from "../hooks/data";
import { resolveLanguage } from "../i18n";
import { errMsg } from "../hooks/resource";
import { useToast } from "../hooks/useToast";
import { useMcpInfo } from "../hooks/mcp";
import { useUpdateState, confirmAndInstall } from "../hooks/update";
import InfoTip from "./InfoTip";
import DiskPanel from "./DiskPanel";
import DiagnosticPanel from "./DiagnosticPanel";
import { setAdvanced, useAdvanced } from "../hooks/advanced";
import ProfilesPanel from "./ProfilesPanel";
import RoutingPanel from "./RoutingPanel";
import StatusDot from "./StatusDot";
import { demoRes, startDemo, stopDemo } from "../hooks/demo";

const LANGUAGES: readonly LanguageSetting[] = ["system", "fr", "en"];

/** Compacteur de sorties d'outils : désactivé par défaut, pas encore validé au banc. */
function CompactSettings({ enabled, thresholdBytes }: { enabled: boolean; thresholdBytes: number }) {
  const { t } = useTranslation();
  const toast = useToast();
  const [kb, setKb] = useState<string>(String(Math.round(thresholdBytes / 1024)));
  const fail = (err: unknown) => toast.error(`${t("settings.saveFailed")} : ${errMsg(err)}`);
  const commit = () => {
    const n = Number(kb);
    if (!Number.isFinite(n) || n < 1) {
      setKb(String(Math.round(thresholdBytes / 1024)));
      return;
    }
    if (Math.round(n * 1024) !== thresholdBytes) {
      void updateSettings({ compact: { thresholdBytes: Math.round(n * 1024) } }).catch(fail);
    }
  };
  return (
    <div className="settings-block" aria-labelledby="set-compact">
      <h3 id="set-compact" className="settings-h with-icon">
        <Gauge size={14} aria-hidden="true" />
        {t("compact.title")}
        <InfoTip label={t("compact.infoLabel")}>
          <p>{t("compact.info")}</p>
        </InfoTip>
      </h3>
      <ul className="notif-list">
        <li className="notif-row">
          <span>{t("compact.enable")}</span>
          <label className="switch">
            <input
              type="checkbox"
              role="switch"
              checked={enabled}
              aria-label={t("compact.enable")}
              data-testid="compact-switch"
              onChange={(e) => void updateSettings({ compact: { enabled: e.target.checked } }).catch(fail)}
            />
            <span className="switch-track" aria-hidden="true" />
          </label>
        </li>
        <li className="notif-row">
          <span>{t("compact.threshold")}</span>
          <input
            type="number"
            min={1}
            className="input"
            value={kb}
            aria-label={t("compact.threshold")}
            data-testid="compact-threshold"
            onChange={(e) => setKb(e.target.value)}
            onBlur={commit}
          />
        </li>
      </ul>
    </div>
  );
}

interface BudgetProps {
  cli: CliInfo;
  budget: Budget | undefined;
  disabled: boolean;
  onSave: (patch: SettingsPatch) => Promise<void>;
}

/** Budget par fenêtre de 5 h et de 7 jours, pour les CLI sans quota dans leurs journaux. */
function BudgetFields({ cli, budget, disabled, onSave }: BudgetProps) {
  const { t } = useTranslation();
  const toast = useToast();
  const [draft, setDraft] = useState<{ fiveHour?: string; week?: string }>({});
  const unit: BudgetUnit = budget?.unit ?? "tokens";
  const text = (k: "fiveHour" | "week"): string => draft[k] ?? (budget?.[k] == null ? "" : String(budget[k]));
  const refValue = settingsRes.use("all").data?.referenceWeekUsd[cli.id];
  const [refDraft, setRefDraft] = useState<string | undefined>(undefined);

  const commitRef = (raw: string) => {
    setRefDraft(undefined);
    const trimmed = raw.trim();
    const value = trimmed === "" ? null : Number(trimmed);
    if (value !== null && (!Number.isFinite(value) || value < 0)) {
      toast.error(t("settings.cli.budget.invalid"));
      return;
    }
    if (value === (refValue ?? null)) return;
    void onSave({ referenceWeekUsd: { [cli.id]: value } });
  };

  const commit = (k: "fiveHour" | "week", raw: string) => {
    setDraft((d) => ({ ...d, [k]: undefined }));
    const trimmed = raw.trim();
    const value = trimmed === "" ? null : Number(trimmed);
    if (value !== null && (!Number.isFinite(value) || value < 0)) {
      toast.error(t("settings.cli.budget.invalid"));
      return;
    }
    if (value === (budget?.[k] ?? null)) return;
    const other = k === "fiveHour" ? budget?.week : budget?.fiveHour;
    if (value === null && (other ?? null) === null) {
      void onSave({ budgets: { [cli.id]: null } });
      return;
    }
    void onSave({ budgets: { [cli.id]: { unit, [k]: value } } });
  };

  const changeUnit = (u: BudgetUnit) => {
    if (u === unit) return;
    void onSave({ budgets: { [cli.id]: { unit: u } } });
  };

  const field = (k: "fiveHour" | "week") => {
    const id = `budget-${cli.id}-${k}`;
    return (
      <div className="field">
        <label htmlFor={id}>{t(`settings.cli.budget.${k}`)}</label>
        <input
          id={id}
          type="number"
          min={0}
          step="any"
          inputMode="decimal"
          className="mono"
          value={text(k)}
          disabled={disabled}
          placeholder={t("settings.cli.budget.placeholder")}
          onChange={(e) => setDraft((d) => ({ ...d, [k]: e.target.value }))}
          onBlur={(e) => commit(k, e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter") commit(k, e.currentTarget.value);
          }}
        />
      </div>
    );
  };

  return (
    <div className="budget" role="group" aria-label={`${t("settings.cli.budget.title")} : ${cli.name}`}>
      <span className="budget-title">{t("settings.cli.budget.title")}</span>
      <div className="budget-row">
        <div className="field">
          <label htmlFor={`budget-${cli.id}-unit`}>{t("settings.cli.budget.unit")}</label>
          <select
            id={`budget-${cli.id}-unit`}
            value={unit}
            disabled={disabled}
            onChange={(e) => changeUnit(e.target.value === "usd" ? "usd" : "tokens")}
          >
            <option value="tokens">{t("settings.cli.budget.units.tokens")}</option>
            <option value="usd">{t("settings.cli.budget.units.usd")}</option>
          </select>
        </div>
        {field("fiveHour")}
        {field("week")}
      </div>
      <div className="budget-row">
        <div className="field">
          <label htmlFor={`budget-${cli.id}-ref`}>{t("settings.cli.budget.reference")}</label>
          <input
            id={`budget-${cli.id}-ref`}
            type="number"
            min={0}
            step="any"
            inputMode="decimal"
            className="mono"
            value={refDraft ?? (refValue === undefined ? "" : String(refValue))}
            disabled={disabled}
            title={t("settings.cli.budget.referenceHint")}
            placeholder="100"
            onChange={(e) => setRefDraft(e.target.value)}
            onBlur={(e) => commitRef(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") commitRef(e.currentTarget.value);
            }}
          />
        </div>
        <p className="muted small">{t("settings.cli.budget.referenceHint")}</p>
      </div>
    </div>
  );
}

type NotifSwitch = "sessionEnd" | "waiting" | "drift";
const NOTIF_SWITCHES: readonly NotifSwitch[] = ["sessionEnd", "waiting", "drift"];

/** Réglages des alertes : trois interrupteurs et deux seuils. */
function NotificationFields({ value }: { value: Notifications }) {
  const { t } = useTranslation();
  const toast = useToast();
  const [draft, setDraft] = useState<{ waitingSeconds?: string; driftTokensPer10Min?: string }>({});

  const save = async (patch: Partial<Notifications>) => {
    try {
      await updateSettings({ notifications: patch });
    } catch (e) {
      toast.error(`${t("settings.saveFailed")} : ${errMsg(e)}`);
    }
  };

  const commit = (k: "waitingSeconds" | "driftTokensPer10Min", raw: string) => {
    setDraft((d) => ({ ...d, [k]: undefined }));
    const n = Number(raw.trim());
    if (!Number.isInteger(n) || n < 1) {
      toast.error(t("settings.notifications.invalid"));
      return;
    }
    if (n !== value[k]) void save({ [k]: n });
  };

  const num = (k: "waitingSeconds" | "driftTokensPer10Min", label: string) => {
    const id = `notif-${k}`;
    return (
      <div className="field field--narrow">
        <label htmlFor={id}>{label}</label>
        <input
          id={id}
          type="number"
          min={1}
          step={1}
          inputMode="numeric"
          className="mono"
          value={draft[k] ?? String(value[k])}
          onChange={(e) => setDraft((d) => ({ ...d, [k]: e.target.value }))}
          onBlur={(e) => commit(k, e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter") commit(k, e.currentTarget.value);
          }}
        />
      </div>
    );
  };

  return (
    <>
      <p className="muted small">{t("settings.notifications.hint")}</p>
      <ul className="notif-switches">
        {NOTIF_SWITCHES.map((k) => (
          <li key={k} className="notif-row">
            <span>{t(`settings.notifications.${k}`)}</span>
            <label className="switch">
              <input
                type="checkbox"
                role="switch"
                checked={value[k]}
                aria-label={t(`settings.notifications.${k}`)}
                onChange={(e) => void save({ [k]: e.target.checked })}
              />
              <span className="switch-track" aria-hidden="true" />
            </label>
          </li>
        ))}
        <li className="notif-row">
          <span>{t("settings.notifications.toastActions")}</span>
          <label className="switch">
            <input
              type="checkbox"
              role="switch"
              checked={value.toastActions}
              aria-label={t("settings.notifications.toastActions")}
              data-testid="toast-actions-switch"
              onChange={(e) => void save({ toastActions: e.target.checked })}
            />
            <span className="switch-track" aria-hidden="true" />
          </label>
        </li>
      </ul>
      <p className="muted small">{t("settings.notifications.toastActionsHint")}</p>
      {num("waitingSeconds", t("settings.notifications.waitingSeconds"))}
      {num("driftTokensPer10Min", t("settings.notifications.driftTokens"))}
    </>
  );
}

interface CliRowProps {
  cli: CliInfo;
  isDefault: boolean;
  budget: Budget | undefined;
}

function CliRow({ cli, isDefault, budget }: CliRowProps) {
  const { t } = useTranslation();
  const toast = useToast();
  const [draft, setDraft] = useState<string | null>(null);
  const path = draft ?? cli.customPath ?? "";
  const [saving, setSaving] = useState<boolean>(false);
  const [testing, setTesting] = useState<boolean>(false);
  const busy = saving || testing;

  const save = async (patch: SettingsPatch) => {
    setSaving(true);
    try {
      await updateSettings(patch);
    } catch (e) {
      toast.error(`${t("settings.saveFailed")} : ${errMsg(e)}`);
    } finally {
      setSaving(false);
    }
  };

  const commitPath = (value: string) => {
    const next = value.trim();
    setDraft(null);
    if (next === (cli.customPath ?? "")) return;
    void save({ clis: { [cli.id]: { customPath: next === "" ? null : next } } });
  };

  const browse = async () => {
    try {
      const picked = await open({ multiple: false, directory: false, title: t("settings.cli.pickTitle") });
      if (typeof picked === "string") {
        commitPath(picked);
      }
    } catch (e) {
      toast.error(`${t("settings.cli.pickFailed")} : ${errMsg(e)}`);
    }
  };

  const test = async () => {
    setTesting(true);
    try {
      const info = await invoke<CliInfo>("test_cli", { id: cli.id });
      const list = clisRes.peek("all").data;
      if (list !== undefined) clisRes.set("all", list.map((c) => (c.id === info.id ? info : c)));
      if (info.pathError !== null) toast.error(t("settings.cli.pathNotFound", { path: info.customPath ?? "" }));
      else if (!info.installed) toast.error(t("settings.cli.testMissing", { name: info.name }));
      else toast.success(t("settings.cli.testOk", { name: info.name, version: info.version ?? "?" }));
    } catch (e) {
      toast.error(`${t("settings.cli.testFailed")} : ${errMsg(e)}`);
    } finally {
      setTesting(false);
    }
  };

  const status = cli.installed ? cli.auth : "none";
  const stateText = cli.installed
    ? `${t("clis.installed")} · ${t(`clis.auth.${cli.auth}`)}`
    : t("clis.notInstalled");
  const pathId = `cli-path-${cli.id}`;

  return (
    <li className={cli.enabled ? "cli-card" : "cli-card cli-card--off"} aria-busy={busy}>
      <div className="cli-card-head">
        <StatusDot status={status} label={stateText} />
        <span className="cli-card-name">{cli.name}</span>
        {isDefault && <span className="tag">{t("settings.cli.defaultTag")}</span>}
        <label className="switch">
          <input
            type="checkbox"
            role="switch"
            checked={cli.enabled}
            disabled={busy}
            aria-label={t("settings.cli.enabledLabel", { name: cli.name })}
            onChange={(e) => void save({ clis: { [cli.id]: { enabled: e.target.checked } } })}
          />
          <span className="switch-track" aria-hidden="true" />
        </label>
      </div>
      <p className="cli-card-meta muted small">
        {stateText}
        {cli.version !== null ? ` · ${cli.version}` : ""}
      </p>
      <p className="cli-card-meta mono small" title={cli.path ?? undefined}>
        <span className="muted">{t("settings.cli.detectedPath")} : </span>
        {cli.path ?? t("settings.cli.none")}
      </p>
      <div className="field">
        <label htmlFor={pathId}>{t("settings.cli.customPath")}</label>
        <div className="path-row">
          <input
            id={pathId}
            className="mono"
            value={path}
            disabled={busy}
            placeholder={t("settings.cli.customPathPlaceholder")}
            aria-invalid={cli.pathError !== null}
            onChange={(e) => setDraft(e.target.value)}
            onBlur={(e) => commitPath(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") commitPath(e.currentTarget.value);
            }}
          />
          <button
            type="button"
            className="btn btn--soft"
            disabled={busy}
            onClick={() => void browse()}
          >
            <FolderOpen size={14} aria-hidden="true" /> {t("settings.cli.browse")}
          </button>
          <button
            type="button"
            className="btn btn--soft"
            disabled={busy}
            aria-busy={testing}
            onClick={() => void test()}
          >
            {testing ? <Loader2 size={14} className="spin" aria-hidden="true" /> : <FlaskConical size={14} aria-hidden="true" />}{" "}
            {testing ? t("settings.cli.testing") : t("settings.cli.test")}
          </button>
        </div>
        {cli.pathError !== null && (
          <p role="alert" className="alert alert--inline">
            {t("settings.cli.pathNotFound", { path: cli.customPath ?? "" })}
          </p>
        )}
      </div>
      <BudgetFields cli={cli} budget={budget} disabled={saving} onSave={save} />
    </li>
  );
}

interface Props {
  /** Catégorie affichée (une seule à la fois). */
  category: SettingsCategoryId;
  /** Identifiant de la section à faire défiler à l'ouverture. */
  section?: string | null;
  /** Relance le parcours de prise en main. */
  onOnboarding?: () => void;
  /** La démo vient de démarrer (identifiant de son projet) ou d'être quittée (`null`). */
  onDemoChanged?: (projectId: number | null) => void;
}

/** Prise en main et mode démo. */
function GuidePanel({ onOnboarding, onDemoChanged }: Pick<Props, "onOnboarding" | "onDemoChanged">) {
  const { t } = useTranslation();
  const toast = useToast();
  const demo = demoRes.use("all").data;
  const [busy, setBusy] = useState<boolean>(false);
  const active = demo?.active === true;

  const toggle = async () => {
    setBusy(true);
    try {
      const s = active ? await stopDemo() : await startDemo();
      await projectsRes.reload("all");
      await demoRes.reload("all");
      onDemoChanged?.(s.active ? s.projectId : null);
    } catch (e) {
      toast.error(`${t(active ? "demo.stopFailed" : "demo.startFailed")} : ${errMsg(e)}`);
    } finally {
      setBusy(false);
    }
  };

  return (
    <>
      <p className="muted small">{t("settings.guide.hint")}</p>
      <div className="guide-actions">
        <button type="button" className="btn btn--soft" onClick={onOnboarding} data-testid="onboarding-relaunch">
          <Rocket size={14} aria-hidden="true" /> {t("settings.guide.relaunch")}
        </button>
        <button type="button" className="btn btn--soft" disabled={busy} onClick={() => void toggle()} data-testid="demo-toggle">
          {busy ? (
            <Loader2 size={14} className="spin" aria-hidden="true" />
          ) : active ? (
            <LogOut size={14} aria-hidden="true" />
          ) : (
            <Play size={14} aria-hidden="true" />
          )}{" "}
          {t(active ? "demo.quit" : "settings.guide.demo")}
        </button>
      </div>
      <p className="muted small">{t("demo.hint")}</p>
    </>
  );
}

function SettingsView({ category, section = null, onOnboarding, onDemoChanged }: Props) {
  const advanced = useAdvanced();
  const { t, i18n } = useTranslation();
  const mcp = useMcpInfo();
  const toast = useToast();
  const settings = settingsRes.use("all");
  const clisState = clisRes.use("all");
  const [dataDir, setDataDir] = useState<string>("");
  const [version, setVersion] = useState<string>("");
  const [langSaving, setLangSaving] = useState<boolean>(false);
  const [defaultSaving, setDefaultSaving] = useState<boolean>(false);
  const [opening, setOpening] = useState<boolean>(false);
  const [upd, setUpd] = useState<UpdateStatus | null>(null);
  const [live] = useUpdateState();
  const [updBusy, setUpdBusy] = useState<"check" | "install" | null>(null);

  const checkUpdate = async () => {
    setUpdBusy("check");
    try {
      setUpd(await invoke<UpdateStatus>("update_check"));
    } catch (e) {
      setUpd(null);
      toast.error(`${t("settings.about.update.failed")} : ${errMsg(e)}`);
    } finally {
      setUpdBusy(null);
    }
  };

  const installUpdate = async (version: string) => {
    setUpdBusy("install");
    const sessions = await invoke<{ status: string }[]>("list_sessions").catch(() => []);
    const running = sessions.filter((x) => x.status === "running").length;
    const err = await confirmAndInstall(t, version, running);
    setUpdBusy(null);
    if (err !== null) toast.error(`${t("update.installFailed")} : ${err}`);
  };

  useEffect(() => {
    invoke<string>("data_dir").then(setDataDir).catch((e: unknown) => setDataDir(errMsg(e)));
    invoke<string>("app_version").then(setVersion).catch(() => setVersion("?"));
  }, []);

  const data = settings.data;
  const ready = data !== undefined;

  useEffect(() => {
    if (section === null || !ready) return;
    document.getElementById(section)?.scrollIntoView({ block: "start" });
  }, [section, ready, category]);

  const clis = clisState.data;
  const show = (id: string): boolean => categoryOfBlock(id) === category;
  const rootRef = useRef<HTMLElement>(null);

  // Changement de catégorie sans ancre : retour en haut de la page.
  useEffect(() => {
    if (section === null && rootRef.current?.parentElement) rootRef.current.parentElement.scrollTop = 0;
  }, [category, section]);

  const changeLanguage = async (language: LanguageSetting) => {
    setLangSaving(true);
    try {
      await updateSettings({ language });
      toast.success(i18n.t("settings.saved", { lng: resolveLanguage(language) }));
    } catch (e) {
      toast.error(`${t("settings.saveFailed")} : ${errMsg(e)}`);
    } finally {
      setLangSaving(false);
    }
  };

  const changeDefault = async (id: string) => {
    setDefaultSaving(true);
    try {
      await updateSettings({ defaultCliId: id === "" ? null : id });
    } catch (e) {
      toast.error(`${t("settings.saveFailed")} : ${errMsg(e)}`);
    } finally {
      setDefaultSaving(false);
    }
  };

  const openDir = async () => {
    setOpening(true);
    try {
      await invoke<void>("open_data_dir");
    } catch (e) {
      toast.error(`${t("settings.about.openFailed")} : ${errMsg(e)}`);
    } finally {
      setOpening(false);
    }
  };

  const options = (clis ?? []).filter(launchable);
  const defaultValue = options.some((c) => c.id === data?.defaultCliId) ? (data?.defaultCliId ?? "") : "";

  return (
    <section ref={rootRef} className="settings" aria-label={t("settings.title")}>
      <header className="settings-head">
        <h2 className="settings-title">{t(`settings.nav.categories.${category}.title`)}</h2>
        <p className="settings-intro">{t(`settings.nav.categories.${category}.intro`)}</p>
      </header>

      {data === undefined && settings.loading && (
        <div className="skeleton-list" role="status" aria-label={t("settings.loading")}>
          <span className="skeleton skeleton-line" />
          <span className="skeleton skeleton-line" />
          <span className="skeleton skeleton-line" />
        </div>
      )}
      {data === undefined && !settings.loading && settings.error !== "" && (
        <div className="empty-inline">
          <p role="alert" className="alert">{`${t("settings.loadFailed")} : ${settings.error}`}</p>
          <button type="button" className="btn btn--soft" onClick={() => void settings.reload()}>
            {t("projects.retry")}
          </button>
        </div>
      )}

      {data !== undefined && (
        <>
          {show("set-general") && (
          <div className="settings-block" aria-labelledby="set-general">
            <h3 id="set-general" className="settings-h with-icon">
              <SlidersHorizontal size={14} aria-hidden="true" />
              {t("settings.general.title")}
            </h3>
            <div className="field field--row">
              <span id="set-lang">{t("settings.general.language")}</span>
              <div className="seg seg--wide" role="group" aria-labelledby="set-lang" aria-busy={langSaving}>
                {LANGUAGES.map((l) => (
                  <button
                    key={l}
                    type="button"
                    disabled={langSaving}
                    aria-pressed={data.language === l}
                    onClick={() => void changeLanguage(l)}
                  >
                    {t(`settings.general.lang.${l}`)}
                  </button>
                ))}
              </div>
            </div>
            <div className="field field--row">
              <span id="set-advanced-mode">{t("settings.general.advanced")}</span>
              <label className="switch">
                <input
                  type="checkbox"
                  role="switch"
                  checked={advanced}
                  aria-labelledby="set-advanced-mode"
                  data-testid="advanced-switch"
                  onChange={(e) => setAdvanced(e.target.checked)}
                />
                <span className="switch-track" aria-hidden="true" />
              </label>
            </div>
            <p className="muted small">{t("settings.general.advancedHint")}</p>
          </div>
          )}

          {show("set-notif") && (
          <div className="settings-block" aria-labelledby="set-notif">
            <h3 id="set-notif" className="settings-h with-icon">
              <Bell size={14} aria-hidden="true" />
              {t("settings.notifications.title")}
            </h3>
            <NotificationFields value={data.notifications} />
          </div>
          )}

          {show("set-clis") && (
          <div className="settings-block" aria-labelledby="set-clis">
            <h3 id="set-clis" className="settings-h with-icon">
              <SquareTerminal size={14} aria-hidden="true" />
              {t("settings.cli.title")}
            </h3>
            <label className="field field--narrow">
              <span>{t("settings.cli.default")}</span>
              <select
                value={defaultValue}
                disabled={defaultSaving}
                aria-busy={defaultSaving}
                onChange={(e) => void changeDefault(e.target.value)}
              >
                <option value="">{t("settings.cli.defaultNone")}</option>
                {options.map((c) => (
                  <option key={c.id} value={c.id}>
                    {c.name}
                  </option>
                ))}
              </select>
            </label>
            {clis === undefined && clisState.loading && (
              <div className="skeleton-list" role="status" aria-label={t("clis.loading")}>
                <span className="skeleton skeleton-row" />
                <span className="skeleton skeleton-row" />
              </div>
            )}
            {clis === undefined && !clisState.loading && clisState.error !== "" && (
              <p role="alert" className="alert">{`${t("clis.refreshFailed")} : ${clisState.error}`}</p>
            )}
            <ul className="cli-cards">
              {(clis ?? []).map((c) => (
                <CliRow key={c.id} cli={c} isDefault={defaultValue === c.id} budget={data.budgets[c.id]} />
              ))}
            </ul>
            <AdaptersPanel />
          </div>
          )}

          {show("set-profiles") && (
          <div className="settings-block" aria-labelledby="set-profiles">
            <h3 id="set-profiles" className="settings-h with-icon">
              <UserCog size={14} aria-hidden="true" />
              {t("profiles.title")}
            </h3>
            <ProfilesPanel />
          </div>
          )}

          {show("set-routing") && (
          <div className="settings-block" aria-labelledby="set-routing">
            <h3 id="set-routing" className="settings-h with-icon">
              <Gauge size={14} aria-hidden="true" />
              {t("routing.title")}
            </h3>
            <RoutingPanel />
          </div>
          )}

          {show("set-compact") && <CompactSettings enabled={data.compact.enabled} thresholdBytes={data.compact.thresholdBytes} />}

          {show("set-disk") && (
          <div className="settings-block" aria-labelledby="set-disk">
            <h3 id="set-disk" className="settings-h with-icon">
              <HardDrive size={14} aria-hidden="true" />
              {t("disk.title")}
            </h3>
            <p className="muted small">{t("disk.hint")}</p>
            <DiskPanel projectId={null} />
          </div>
          )}

          {show("set-guide") && (
          <div className="settings-block" aria-labelledby="set-guide">
            <h3 id="set-guide" className="settings-h with-icon">
              <Rocket size={14} aria-hidden="true" />
              {t("settings.guide.title")}
            </h3>
            <GuidePanel onOnboarding={onOnboarding} onDemoChanged={onDemoChanged} />
          </div>
          )}

          {show("set-advanced") && (
          <div className="settings-block" aria-labelledby="set-advanced">
            <h3 id="set-advanced" className="settings-h with-icon">
              <Network size={14} aria-hidden="true" />
              {t("settings.advanced.title")}
            </h3>
            <dl className="about">
              <dt>{t("settings.advanced.mcpUrl")}</dt>
              <dd className="about-dir">
                <span className="mono small" data-testid="mcp-url">{mcp.url ?? "—"}</span>
                <span className="tag">
                  {t(mcp.active ? "settings.advanced.mcpActive" : "settings.advanced.mcpInactive")}
                </span>
              </dd>
            </dl>
            <p className="muted small">{t("settings.advanced.mcpHint")}</p>
            <ul className="notif-switches">
              <li className="notif-row">
                <span>{t("settings.advanced.otel")}</span>
                <label className="switch">
                  <input
                    type="checkbox"
                    role="switch"
                    checked={data.telemetry.injectOtel}
                    aria-label={t("settings.advanced.otel")}
                    data-testid="otel-switch"
                    onChange={(e) =>
                      void updateSettings({ telemetry: { injectOtel: e.target.checked } }).catch((err: unknown) =>
                        toast.error(`${t("settings.saveFailed")} : ${errMsg(err)}`),
                      )
                    }
                  />
                  <span className="switch-track" aria-hidden="true" />
                </label>
              </li>
              <li className="notif-row">
                <span>{t("settings.advanced.autoResume")}</span>
                <label className="switch">
                  <input
                    type="checkbox"
                    role="switch"
                    checked={data.autoResume}
                    aria-label={t("settings.advanced.autoResume")}
                    data-testid="auto-resume-switch"
                    onChange={(e) =>
                      void updateSettings({ autoResume: e.target.checked }).catch((err: unknown) =>
                        toast.error(`${t("settings.saveFailed")} : ${errMsg(err)}`),
                      )
                    }
                  />
                  <span className="switch-track" aria-hidden="true" />
                </label>
              </li>
            </ul>
            <p className="muted small">{t("settings.advanced.otelHint")}</p>
            <p className="muted small">{t("settings.advanced.autoResumeHint")}</p>
          </div>
          )}

          {show("set-skills-lib") && (
          <div className="settings-block" aria-labelledby="set-skills-lib" data-testid="settings-skills-lib">
            <h3 id="set-skills-lib" className="settings-h">
              {t("skillsLib.settings.title")}
            </h3>
            <SkillsLibSettings />
          </div>
          )}

          {show("set-diagnostic") && <DiagnosticPanel />}

          {show("set-vault") && (
          <div className="settings-block" data-testid="settings-secrets">
            <VaultPanel />
          </div>
          )}

          {show("set-about") && (
          <div className="settings-block" aria-labelledby="set-about">
            <h3 id="set-about" className="settings-h with-icon">
              <Info size={14} aria-hidden="true" />
              {t("settings.about.title")}
            </h3>
            <dl className="about">
              <dt>{t("settings.about.version")}</dt>
              <dd className="mono">v{version}</dd>
              <dt>{t("settings.about.dataDir")}</dt>
              <dd className="about-dir">
                <span className="mono small" title={dataDir}>{dataDir}</span>
                <button
                  type="button"
                  className="btn btn--soft"
                  disabled={opening || dataDir === ""}
                  aria-busy={opening}
                  onClick={() => void openDir()}
                >
                  {opening ? <Loader2 size={14} className="spin" aria-hidden="true" /> : <FolderOpen size={14} aria-hidden="true" />}{" "}
                  {t("settings.about.open")}
                </button>
              </dd>
              <dt>{t("settings.about.update.label")}</dt>
              <dd className="about-dir">
                <button
                  type="button"
                  className="btn btn--soft"
                  style={{ whiteSpace: "nowrap" }}
                  disabled={updBusy !== null}
                  aria-busy={updBusy === "check"}
                  data-testid="update-check"
                  onClick={() => void checkUpdate()}
                >
                  {updBusy === "check" ? <Loader2 size={14} className="spin" aria-hidden="true" /> : null}{" "}
                  {updBusy === "check" ? t("settings.about.update.checking") : t("settings.about.update.check")}
                </button>
                {upd?.status === "available" ? (
                  <button
                    type="button"
                    className="btn"
                    disabled={updBusy !== null}
                    aria-busy={updBusy === "install"}
                    onClick={() => void installUpdate(upd.version)}
                  >
                    {updBusy === "install"
                      ? t("settings.about.update.installing")
                      : t("settings.about.update.install", { version: upd.version })}
                  </button>
                ) : null}
              </dd>
            </dl>
            <p className="small" role="status" data-testid="update-status">
              {upd?.status === "disabled" && t("settings.about.update.disabled")}
              {upd?.status === "upToDate" && t("settings.about.update.upToDate")}
              {upd?.status === "available" &&
                t("settings.about.update.available", { version: upd.version, current: upd.current })}
            </p>
            <p className="small" role="status" data-testid="update-live">
              {live?.status === "downloading" &&
                t("update.state.downloading", { version: live.version, percent: live.percent })}
              {live?.status === "ready" && t("update.state.ready", { version: live.version })}
              {live?.status === "error" && t("update.state.error", { message: live.message })}
            </p>
            <fieldset className="update-modes" data-testid="update-mode">
              <legend className="small">
                {t("update.modeLabel")} <InfoTip label={t("update.tipLabel")} testId="update-tip">{t("update.tip")}</InfoTip>
              </legend>
              {(["off", "notify", "auto"] as const).map((m) => (
                <label key={m} className="update-mode">
                  <input
                    type="radio"
                    name="update-mode"
                    value={m}
                    checked={data.updateMode === m}
                    data-testid={`update-mode-${m}`}
                    onChange={() =>
                      void updateSettings({ updateMode: m }).catch((err: unknown) =>
                        toast.error(`${t("update.saveFailed")} : ${errMsg(err)}`),
                      )
                    }
                  />
                  <span>
                    <strong>{t(`update.mode.${m}`)}</strong>
                    <span className="muted small update-mode-hint">{t(`update.mode.${m}Hint`)}</span>
                  </span>
                </label>
              ))}
            </fieldset>
          </div>
          )}
        </>
      )}
    </section>
  );
}

export default SettingsView;
