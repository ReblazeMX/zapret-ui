import { useEffect, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import {
  FolderOpen,
  Download,
  RefreshCw,
  Upload,
  Trash2,
  AlertTriangle,
  Pencil,
} from "lucide-react";
import Modal from "../components/Modal";
import { api, normalizeError } from "../api";
import { useStore } from "../store";
import type {
  ActiveFakes,
  GameFilter,
  HostsDiff,
  ListFile,
  PackVersionInfo,
} from "../types";

function Toggle({
  checked,
  onChange,
  label,
}: {
  checked: boolean;
  onChange: (v: boolean) => void;
  label: string;
}) {
  return (
    <button
      className="flex w-full items-center justify-between gap-3 py-1.5 text-left text-xs"
      onClick={() => onChange(!checked)}
    >
      <span>{label}</span>
      <span
        className={`relative h-5 w-9 shrink-0 rounded-full transition-colors ${
          checked ? "bg-accent" : "bg-slate-300 dark:bg-slate-600"
        }`}
      >
        <span
          className={`absolute top-0.5 h-4 w-4 rounded-full bg-white transition-all ${
            checked ? "left-[18px]" : "left-0.5"
          }`}
        />
      </span>
    </button>
  );
}

function validRange(s: string): boolean {
  const cleaned = s.replace(/\s/g, "");
  if (!cleaned) return false;
  return cleaned.split(",").every((item) => {
    const m = item.match(/^(\d{1,5})(?:-(\d{1,5}))?$/);
    if (!m) return false;
    if (m[1].startsWith("0") || (m[2] && m[2].startsWith("0"))) return false;
    const a = Number(m[1]);
    const b = m[2] ? Number(m[2]) : a;
    return a >= 1 && b <= 65535 && a <= b;
  });
}

export default function Settings() {
  const t = useStore((s) => s.t);
  const config = useStore((s) => s.config);
  const status = useStore((s) => s.status);
  const patchConfig = useStore((s) => s.patchConfig);
  const refreshStatus = useStore((s) => s.refreshStatus);
  const refreshStrategies = useStore((s) => s.refreshStrategies);
  const toast = useStore((s) => s.toast);
  const updateProgress = useStore((s) => s.updateProgress);
  const setUpdateProgress = useStore((s) => s.setUpdateProgress);
  const busy = useStore((s) => s.busy);
  const appUpdate = useStore((s) => s.appUpdate);
  const appUpdateInstalling = useStore((s) => s.appUpdateInstalling);
  const appUpdateError = useStore((s) => s.appUpdateError);
  const storeCheckAppUpdate = useStore((s) => s.checkAppUpdate);
  const storeInstallAppUpdate = useStore((s) => s.installAppUpdate);

  const [gf, setGf] = useState<GameFilter>({
    mode: "disabled",
    tcpRange: "1024-65535",
    udpRange: "1024-65535",
  });
  const [ytMode, setYtMode] = useState("ws-disorder");
  const [ipsetMode, setIpsetMode] = useState("loaded");
  const [fakes, setFakes] = useState<ActiveFakes | null>(null);
  const [lists, setLists] = useState<ListFile[] | null>(null);
  const [selDiscord, setSelDiscord] = useState("");
  const [selGame, setSelGame] = useState("");
  const [packInfo, setPackInfo] = useState<PackVersionInfo | null>(null);
  const [checkingPack, setCheckingPack] = useState(false);
  const [updatingPack, setUpdatingPack] = useState(false);
  const [hostsDiff, setHostsDiff] = useState<HostsDiff | null>(null);
  const [hostsOpen, setHostsOpen] = useState(false);
  const [restartOpen, setRestartOpen] = useState(false);
  const [removeOpen, setRemoveOpen] = useState(false);
  const [appUpdateMsg, setAppUpdateMsg] = useState<string | null>(null);
  const [checkingApp, setCheckingApp] = useState(false);

  const engineKey = JSON.stringify(status?.engine ?? null);
  useEffect(() => {
    if (status?.engine) {
      setGf(status.engine.gameFilter);
      setYtMode(status.engine.youtubeWsMode);
      setIpsetMode(status.engine.ipsetMode);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [engineKey]);

  useEffect(() => {
    if (status?.zapretDir) {
      void api.getFakes().then((f) => {
        setFakes(f);
        setSelDiscord(f.discord ?? f.available[0]?.name ?? "");
        setSelGame(f.game ?? f.available[0]?.name ?? "");
      }).catch(() => undefined);
    }
  }, [status?.zapretDir]);

  useEffect(() => {
    if (!status?.zapretDir) {
      setLists(null);
      return;
    }
    void api
      .listFiles()
      .then(setLists)
      .catch(() => setLists([]));
  }, [status?.zapretDir]);

  if (!config) return null;

  const connected =
    status?.service.state === "RUNNING" && status?.service.winwsRunning;

  const afterEngineChange = async () => {
    await refreshStatus();
    if (connected) setRestartOpen(true);
  };

  const applyGameFilter = async () => {
    if (gf.mode !== "disabled" && (!validRange(gf.tcpRange) || !validRange(gf.udpRange))) {
      toast("bad", t("settings.rangeInvalid"));
      return;
    }
    try {
      await api.setGameFilter(gf);
      await afterEngineChange();
    } catch (e) {
      toast("bad", normalizeError(e).message);
    }
  };

  const applyYoutubeWs = async (mode: string) => {
    setYtMode(mode);
    try {
      await api.setYoutubeWs(mode);
      await afterEngineChange();
    } catch (e) {
      toast("bad", normalizeError(e).message);
    }
  };

  const applyIpset = async (mode: string) => {
    setIpsetMode(mode);
    try {
      await api.setIpsetMode(mode);
      await afterEngineChange();
    } catch (e) {
      toast("bad", normalizeError(e).message);
    }
  };

  const pickFolder = async () => {
    const picked = await open({ directory: true, multiple: false });
    if (typeof picked !== "string") return;
    try {
      const checkResult = await api.validateFolder(picked);
      if (!checkResult.valid) {
        toast("bad", t("settings.folderInvalid"));
        return;
      }
      await api.setZapretDir(picked);
      await refreshStatus();
      await refreshStrategies();
      if (checkResult.warnings.length > 0) {
        toast(
          "warn",
          t("onboarding.pathWarning", {
            codes: checkResult.warnings.map((w) => w.code).join(", "),
          })
        );
      }
    } catch (e) {
      toast("bad", normalizeError(e).message);
    }
  };

  const checkPack = async () => {
    setCheckingPack(true);
    try {
      setPackInfo(await api.checkPackUpdate());
    } catch (e) {
      toast("bad", normalizeError(e).message);
    } finally {
      setCheckingPack(false);
    }
  };

  const doUpdatePack = async () => {
    setUpdatingPack(true);
    try {
      const outcome = await api.updatePack();
      toast("ok", t("toast.packUpdated", { version: outcome.version }));
      setPackInfo(null);
      await refreshStatus();
      await refreshStrategies();
    } catch (e) {
      toast("bad", normalizeError(e).message);
    } finally {
      setUpdatingPack(false);
      setUpdateProgress(null);
    }
  };

  const doUpdateIpset = async () => {
    try {
      await api.updateIpset();
      toast("ok", t("toast.ipsetUpdated"));
      await refreshStatus();
    } catch (e) {
      toast("bad", normalizeError(e).message);
    }
  };

  const openHosts = async () => {
    try {
      setHostsDiff(await api.getHostsDiff());
      setHostsOpen(true);
    } catch (e) {
      toast("bad", normalizeError(e).message);
    }
  };

  const applyHosts = async () => {
    if (!hostsDiff) return;
    try {
      await api.applyHosts(hostsDiff.remote);
      toast("ok", t("toast.hostsApplied"));
      setHostsOpen(false);
    } catch (e) {
      toast("bad", normalizeError(e).message);
    }
  };

  const checkAppUpdate = async () => {
    setCheckingApp(true);
    setAppUpdateMsg(null);
    const result = await storeCheckAppUpdate(true);
    if (result === "latest") setAppUpdateMsg(t("settings.appUpdateLatest"));
    else if (result === "error")
      setAppUpdateMsg(t("settings.appUpdateStub"));
    setCheckingApp(false);
  };

  const importBat = async () => {
    const picked = await open({
      multiple: false,
      filters: [{ name: "Strategy", extensions: ["bat"] }],
    });
    if (typeof picked === "string") {
      try {
        await api.importBat(picked);
        toast("ok", t("toast.batImported"));
        await refreshStrategies();
      } catch (e) {
        toast("bad", normalizeError(e).message);
      }
    }
  };

  const removeServices = async () => {
    try {
      await api.removeServices();
      toast("info", t("toast.removed"));
      await refreshStatus();
    } catch (e) {
      toast("bad", normalizeError(e).message);
    } finally {
      setRemoveOpen(false);
    }
  };

  return (
    <div className="pt-3">
      <h2 className="text-base font-semibold">{t("settings.title")}</h2>

      <h3 className="section-title">{t("settings.general")}</h3>
      <div className="card py-2">
        <div className="flex items-center justify-between py-1.5 text-xs">
          <span>{t("settings.theme")}</span>
          <select
            className="select w-auto py-1 text-xs"
            value={config.theme}
            onChange={(e) =>
              void patchConfig({ theme: e.target.value as "dark" | "light" }, true)
            }
          >
            <option value="dark">{t("settings.theme.dark")}</option>
            <option value="light">{t("settings.theme.light")}</option>
          </select>
        </div>
        <div className="flex items-center justify-between py-1.5 text-xs">
          <span>{t("settings.language")}</span>
          <select
            className="select w-auto py-1 text-xs"
            value={config.lang}
            onChange={(e) =>
              void patchConfig({ lang: e.target.value as "ru" | "en" }, true)
            }
          >
            <option value="ru">Русский</option>
            <option value="en">English</option>
          </select>
        </div>
        <Toggle
          label={t("settings.autostartGui")}
          checked={config.autostartGui}
          onChange={(v) => void patchConfig({ autostartGui: v }, true)}
        />
        <Toggle
          label={t("settings.startMinimized")}
          checked={config.startMinimized}
          onChange={(v) => void patchConfig({ startMinimized: v }, true)}
        />
        <Toggle
          label={t("settings.closeToTray")}
          checked={config.closeToTray}
          onChange={(v) => void patchConfig({ closeToTray: v }, true)}
        />
        <Toggle
          label={t("settings.serviceAutoStart")}
          checked={config.serviceAutoStart}
          onChange={(v) => void patchConfig({ serviceAutoStart: v }, true)}
        />
        <Toggle
          label={t("settings.removeOnDisconnect")}
          checked={config.removeOnDisconnect}
          onChange={(v) => void patchConfig({ removeOnDisconnect: v }, true)}
        />
        <Toggle
          label={t("settings.autoUpdateCheck")}
          checked={config.autoUpdateCheck}
          onChange={(v) => void patchConfig({ autoUpdateCheck: v }, true)}
        />
      </div>

      <h3 className="section-title">{t("settings.zapretFolder")}</h3>
      <div className="card">
        <p className="break-all font-mono text-[11px] text-slate-500 dark:text-slate-400">
          {config.zapretDir ?? "—"}
        </p>
        {status && status.pathWarnings.length > 0 && (
          <p className="mt-2 flex items-start gap-1.5 text-[11px] text-warn">
            <AlertTriangle size={13} className="mt-px shrink-0" />
            {t("onboarding.pathWarning", {
              codes: status.pathWarnings.map((w) => w.code).join(", "),
            })}
          </p>
        )}
        <button className="btn-ghost mt-2 px-2 py-1 text-xs" onClick={() => void pickFolder()}>
          <FolderOpen size={13} />
          {t("settings.changeFolder")}
        </button>
      </div>

      <h3 className="section-title">{t("settings.engine")}</h3>
      <div className="card">
        <p className="mb-2 text-[10px] text-slate-400">{t("settings.engineHint")}</p>

        <label className="label">{t("settings.gameFilter")}</label>
        <select
          className="select"
          value={gf.mode}
          onChange={(e) => setGf({ ...gf, mode: e.target.value as GameFilter["mode"] })}
        >
          <option value="disabled">{t("settings.gameFilter.disabled")}</option>
          <option value="all">{t("settings.gameFilter.all")}</option>
          <option value="tcp">{t("settings.gameFilter.tcp")}</option>
          <option value="udp">{t("settings.gameFilter.udp")}</option>
        </select>
        {gf.mode !== "disabled" && (
          <div className="mt-2 grid grid-cols-2 gap-2">
            <div>
              <label className="label">{t("settings.tcpRange")}</label>
              <input
                className={`input font-mono text-xs ${
                  validRange(gf.tcpRange) ? "" : "border-bad"
                }`}
                value={gf.tcpRange}
                onChange={(e) => setGf({ ...gf, tcpRange: e.target.value })}
              />
            </div>
            <div>
              <label className="label">{t("settings.udpRange")}</label>
              <input
                className={`input font-mono text-xs ${
                  validRange(gf.udpRange) ? "" : "border-bad"
                }`}
                value={gf.udpRange}
                onChange={(e) => setGf({ ...gf, udpRange: e.target.value })}
              />
            </div>
          </div>
        )}
        <p className="mt-1 text-[10px] text-slate-400">{t("settings.rangeHint")}</p>
        <button className="btn-primary mt-2 px-2 py-1 text-xs" onClick={() => void applyGameFilter()}>
          {t("common.apply")}
        </button>

        <label className="label mt-4">{t("settings.youtubeWs")}</label>
        <select
          className="select"
          value={ytMode}
          onChange={(e) => void applyYoutubeWs(e.target.value)}
        >
          <option value="disabled">disabled</option>
          <option value="ws-fake">ws-fake</option>
          <option value="ws-disorder">ws-disorder</option>
          <option value="ws-disorder2">ws-disorder2</option>
        </select>

        <label className="label mt-4">{t("settings.ipset")}</label>
        <select
          className="select"
          value={ipsetMode}
          onChange={(e) => void applyIpset(e.target.value)}
        >
          <option value="none">{t("settings.ipset.none")}</option>
          <option value="loaded">{t("settings.ipset.loaded")}</option>
          <option value="any">{t("settings.ipset.any")}</option>
        </select>

        <div className="mt-3">
          <Toggle
            label={t("settings.checkUpdates")}
            checked={status?.engine?.checkUpdates ?? false}
            onChange={(v) => {
              void api.setCheckUpdates(v).then(refreshStatus).catch((e) =>
                toast("bad", normalizeError(e).message)
              );
            }}
          />
        </div>
      </div>

      <h3 className="section-title">{t("settings.performance")}</h3>
      <div className="card py-2">
        <p className="mb-2 text-[10px] text-slate-400">
          {t("settings.perfHint")}
        </p>
        <Toggle
          label={t("settings.perfBoost")}
          checked={config.perfBoost}
          onChange={(v) => void patchConfig({ perfBoost: v }, true)}
        />
        {config.perfBoost && (
          <>
            <label className="label mt-2">{t("settings.perfPriority")}</label>
            <select
              className="select"
              value={config.perfPriority}
              onChange={(e) =>
                void patchConfig(
                  {
                    perfPriority: e.target.value as
                      | "normal"
                      | "aboveNormal"
                      | "high",
                  },
                  true
                )
              }
            >
              <option value="normal">{t("settings.perfPriorityNormal")}</option>
              <option value="aboveNormal">
                {t("settings.perfPriorityAbove")}
              </option>
              <option value="high">{t("settings.perfPriorityHigh")}</option>
            </select>
            <Toggle
              label={t("settings.perfEcoQos")}
              checked={config.perfEcoQos}
              onChange={(v) => void patchConfig({ perfEcoQos: v }, true)}
            />
            <Toggle
              label={t("settings.perfPCores")}
              checked={config.perfPCores}
              onChange={(v) => void patchConfig({ perfPCores: v }, true)}
            />
            <Toggle
              label={t("settings.perfThreads")}
              checked={config.perfThreads}
              onChange={(v) => void patchConfig({ perfThreads: v }, true)}
            />
            <Toggle
              label={t("settings.perfIo")}
              checked={config.perfIo}
              onChange={(v) => void patchConfig({ perfIo: v }, true)}
            />
            <Toggle
              label={t("settings.perfSkipCore0")}
              checked={config.perfSkipCore0}
              onChange={(v) => void patchConfig({ perfSkipCore0: v }, true)}
            />
          </>
        )}
      </div>

      <h3 className="section-title">{t("settings.fakes")}</h3>
      <div className="card">
        {fakes === null && <p className="text-xs text-slate-400">—</p>}
        {fakes && (
          <>
            <label className="label">{t("settings.fakeDiscord")}</label>
            <div className="flex gap-2">
              <select
                className="select flex-1"
                value={selDiscord}
                onChange={(e) => setSelDiscord(e.target.value)}
              >
                {fakes.available.map((f) => (
                  <option key={f.name} value={f.name}>
                    {f.name}
                  </option>
                ))}
              </select>
              <button
                className="btn-ghost px-2 py-1 text-xs"
                disabled={!selDiscord}
                onClick={() => {
                  void api.replaceFake("discord", selDiscord).then((f) => {
                    setFakes(f);
                    toast("ok", t("toast.fakeReplaced"));
                  }).catch((e) => toast("bad", normalizeError(e).message));
                }}
              >
                {t("common.apply")}
              </button>
            </div>
            <p className="mt-1 text-[10px] text-slate-400">
              {t("settings.fakeCurrent", { name: fakes.discord ?? "—" })}
            </p>
            <label className="label mt-3">{t("settings.fakeGame")}</label>
            <div className="flex gap-2">
              <select
                className="select flex-1"
                value={selGame}
                onChange={(e) => setSelGame(e.target.value)}
              >
                {fakes.available.map((f) => (
                  <option key={f.name} value={f.name}>
                    {f.name}
                  </option>
                ))}
              </select>
              <button
                className="btn-ghost px-2 py-1 text-xs"
                disabled={!selGame}
                onClick={() => {
                  void api.replaceFake("game", selGame).then((f) => {
                    setFakes(f);
                    toast("ok", t("toast.fakeReplaced"));
                  }).catch((e) => toast("bad", normalizeError(e).message));
                }}
              >
                {t("common.apply")}
              </button>
            </div>
            <p className="mt-1 text-[10px] text-slate-400">
              {t("settings.fakeCurrent", { name: fakes.game ?? "—" })}
            </p>
          </>
        )}
      </div>

      <h3 className="section-title">{t("settings.watchdog")}</h3>
      <div className="card py-2">
        <Toggle
          label={t("settings.watchdogEnabled")}
          checked={config.watchdog.enabled}
          onChange={(v) =>
            void patchConfig({ watchdog: { ...config.watchdog, enabled: v } }, true)
          }
        />
        <Toggle
          label={t("settings.watchdogAutoSwitch")}
          checked={config.watchdog.autoSwitch}
          onChange={(v) =>
            void patchConfig({ watchdog: { ...config.watchdog, autoSwitch: v } }, true)
          }
        />
        <div className="flex items-center justify-between py-1.5 text-xs">
          <span>{t("settings.watchdogRetries")}</span>
          <input
            type="number"
            min={1}
            max={10}
            className="input w-16 py-1 text-xs"
            value={config.watchdog.maxRetries}
            onChange={(e) =>
              void patchConfig(
                {
                  watchdog: {
                    ...config.watchdog,
                    maxRetries: Math.max(1, Math.min(10, Number(e.target.value) || 1)),
                  },
                },
                true
              )
            }
          />
        </div>
        <div className="flex items-center justify-between py-1.5 text-xs">
          <span>{t("settings.watchdogInterval")}</span>
          <input
            type="number"
            min={2}
            max={60}
            className="input w-16 py-1 text-xs"
            value={config.watchdog.intervalSecs}
            onChange={(e) =>
              void patchConfig(
                {
                  watchdog: {
                    ...config.watchdog,
                    intervalSecs: Math.max(2, Math.min(60, Number(e.target.value) || 5)),
                  },
                },
                true
              )
            }
          />
        </div>
      </div>

      <h3 className="section-title">{t("settings.updates")}</h3>
      <div className="card">
        <div className="flex items-center justify-between text-xs">
          <span>
            {t("settings.packVersion")}:{" "}
            <b>{status?.localVersion ?? "—"}</b>
            {packInfo?.remoteVersion && (
              <span className="ml-1 text-slate-400">
                → {packInfo.remoteVersion}
              </span>
            )}
          </span>
          <button
            className="btn-ghost px-2 py-1 text-xs"
            disabled={checkingPack || !status?.zapretDir}
            onClick={() => void checkPack()}
          >
            <RefreshCw size={12} className={checkingPack ? "animate-spin" : ""} />
            {t("settings.checkPack")}
          </button>
        </div>
        {packInfo?.updateAvailable && (
          <button
            className="btn-primary mt-2 w-full text-xs"
            disabled={updatingPack || busy}
            onClick={() => void doUpdatePack()}
          >
            <Download size={13} />
            {updatingPack
              ? `${t("settings.updating")} ${updateProgress?.percent ?? 0}%`
              : t("settings.updatePack")}
          </button>
        )}
        {updatingPack && updateProgress && (
          <div className="mt-2 h-1 overflow-hidden rounded-full bg-black/10 dark:bg-white/10">
            <div
              className="h-full bg-accent transition-all"
              style={{ width: `${updateProgress.percent}%` }}
            />
          </div>
        )}
        <div className="mt-2 flex gap-2">
          <button
            className="btn-ghost flex-1 px-2 py-1 text-xs"
            disabled={!status?.zapretDir || busy}
            onClick={() => void doUpdateIpset()}
          >
            {t("settings.updateIpset")}
          </button>
          <button
            className="btn-ghost flex-1 px-2 py-1 text-xs"
            disabled={busy}
            onClick={() => void openHosts()}
          >
            {t("settings.updateHosts")}
          </button>
        </div>

        <div className="mt-3 border-t border-edge pt-3 dark:border-edge-dark">
          <div className="flex items-center justify-between text-xs">
            <span>{t("settings.appUpdate")}</span>
            <button
              className="btn-ghost px-2 py-1 text-xs"
              disabled={checkingApp || appUpdateInstalling}
              onClick={() => void checkAppUpdate()}
            >
              {checkingApp
                ? t("settings.checkingAppUpdate")
                : t("settings.checkAppUpdate")}
            </button>
          </div>
          {appUpdateMsg && (
            <p className="mt-1 text-[11px] text-slate-400">{appUpdateMsg}</p>
          )}
          {appUpdate && (
            <button
              className="btn-primary mt-2 w-full text-xs"
              disabled={appUpdateInstalling}
              onClick={() => void storeInstallAppUpdate()}
            >
              {appUpdateInstalling
                ? `${
                    updateProgress?.phase === "installing"
                      ? t("update.installing")
                      : t("update.downloading")
                  } ${updateProgress?.percent ?? 0}%`
                : `${t("settings.appUpdateAvailable", {
                    version: appUpdate.version,
                  })} — ${t("settings.appUpdateInstall")}`}
            </button>
          )}
          {appUpdateInstalling && updateProgress && (
            <div className="mt-2 h-1 overflow-hidden rounded-full bg-black/10 dark:bg-white/10">
              <div
                className="h-full bg-accent transition-all"
                style={{ width: `${updateProgress.percent}%` }}
              />
            </div>
          )}
          {appUpdateError && (
            <p className="mt-1 break-words text-[11px] text-bad">
              {appUpdateError}
            </p>
          )}
        </div>
      </div>

      <h3 className="section-title">{t("settings.lists")}</h3>
      <div className="card">
        <p className="mb-2 text-[10px] text-slate-400">
          {t("settings.listsHint")}
        </p>
        {lists === null && (
          <p className="text-xs text-slate-400">{t("common.loading")}</p>
        )}
        {lists !== null && lists.length === 0 && (
          <p className="text-xs text-slate-400">{t("settings.listsEmpty")}</p>
        )}
        {lists !== null && lists.length > 0 && (
          <div className="flex flex-col gap-1.5">
            {lists.map((file) => (
              <div
                key={file.name}
                className="flex items-center justify-between gap-2 rounded-lg bg-black/5 px-2 py-1.5 dark:bg-white/5"
              >
                <div className="min-w-0">
                  <div className="truncate font-mono text-[11px]">
                    {file.name}
                  </div>
                </div>
                <button
                  className="btn-ghost shrink-0 px-2 py-1 text-xs"
                  onClick={() => {
                    void api
                      .openListFile(file.name)
                      .catch((e) =>
                        toast("bad", normalizeError(e).message)
                      );
                  }}
                >
                  <Pencil size={12} />
                  {t("settings.editList")}
                </button>
              </div>
            ))}
          </div>
        )}
      </div>

      <h3 className="section-title">{t("settings.tools")}</h3>
      <div className="card flex flex-col gap-2">
        <button className="btn-ghost w-full text-xs" onClick={() => void importBat()}>
          <Upload size={13} />
          {t("settings.importBat")}
        </button>
        <button
          className="btn-ghost w-full text-xs"
          disabled={busy}
          onClick={() => {
            void api.clearDiscordCache().then(() => {
              toast("ok", t("toast.cacheCleared"));
            }).catch((e) => toast("bad", normalizeError(e).message));
          }}
        >
          <Trash2 size={13} />
          {t("settings.clearDiscord")}
        </button>
        <button className="btn-ghost w-full text-xs" onClick={() => void api.openLogsFolder()}>
          <FolderOpen size={13} />
          {t("settings.openLogs")}
        </button>
        <button
          className="btn-danger w-full text-xs"
          disabled={busy}
          onClick={() => setRemoveOpen(true)}
        >
          <Trash2 size={13} />
          {t("settings.removeServices")}
        </button>
      </div>

      <div className="h-4" />

      <Modal
        open={restartOpen}
        title={t("settings.engine")}
        onClose={() => setRestartOpen(false)}
      >
        <p className="text-xs">{t("settings.restartNeeded")}</p>
        <div className="mt-4 flex justify-end gap-2">
          <button className="btn-ghost" onClick={() => setRestartOpen(false)}>
            {t("settings.later")}
          </button>
          <button
            className="btn-primary"
            onClick={() => {
              setRestartOpen(false);
              void api.restartStrategy().then(refreshStatus).catch((e) =>
                toast("bad", normalizeError(e).message)
              );
            }}
          >
            {t("settings.restart")}
          </button>
        </div>
      </Modal>

      <Modal
        open={removeOpen}
        title={t("settings.removeServices")}
        onClose={() => setRemoveOpen(false)}
      >
        <p className="text-xs leading-relaxed">{t("settings.removeConfirm")}</p>
        <div className="mt-4 flex justify-end gap-2">
          <button className="btn-ghost" onClick={() => setRemoveOpen(false)}>
            {t("common.cancel")}
          </button>
          <button className="btn-danger" onClick={() => void removeServices()}>
            {t("common.confirm")}
          </button>
        </div>
      </Modal>

      <Modal
        open={hostsOpen}
        title={t("settings.hostsTitle")}
        onClose={() => setHostsOpen(false)}
      >
        {hostsDiff && (
          <div className="text-xs">
            <p className={hostsDiff.needsUpdate ? "text-warn" : "text-ok"}>
              {hostsDiff.needsUpdate
                ? t("settings.hostsNeedsUpdate")
                : t("settings.hostsUpToDate")}
            </p>
            <pre className="mt-2 max-h-48 overflow-auto rounded-lg bg-black/5 p-2 font-mono text-[10px] dark:bg-white/5">
              {hostsDiff.remote}
            </pre>
            <div className="mt-3 flex justify-end gap-2">
              <button
                className="btn-ghost"
                onClick={() => {
                  void navigator.clipboard.writeText(hostsDiff.remote);
                  toast("info", t("common.copied"));
                }}
              >
                {t("common.copy")}
              </button>
              {hostsDiff.needsUpdate && (
                <button className="btn-primary" onClick={() => void applyHosts()}>
                  {t("settings.hostsApply")}
                </button>
              )}
            </div>
          </div>
        )}
      </Modal>
    </div>
  );
}
