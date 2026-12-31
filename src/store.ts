import { create } from "zustand";
import { check as checkForUpdate, type Update } from "@tauri-apps/plugin-updater";
import { relaunch } from "@tauri-apps/plugin-process";
import { api, normalizeError, onEvent } from "./api";
import { translate, type Lang, type TKey } from "./i18n";
import type {
  AppConfig,
  AppErrorPayload,
  Availability,
  DiagItem,
  FullStatus,
  LogEntry,
  ProgressEvent,
  Screen,
  StrategyView,
  UpdateProgress,
} from "./types";

export interface Toast {
  id: number;
  kind: "ok" | "warn" | "bad" | "info";
  text: string;
}

interface Connection {
  phase: "idle" | "connecting" | "error";
  step: string;
  error: AppErrorPayload | null;
}

interface Store {
  initialized: boolean;
  screen: Screen;
  config: AppConfig | null;
  status: FullStatus | null;
  strategies: StrategyView[];
  connection: Connection;
  autoProgress: ProgressEvent | null;
  testProgress: ProgressEvent | null;
  updateProgress: UpdateProgress | null;
  toasts: Toast[];
  logs: LogEntry[];
  diagItems: DiagItem[];
  diagRunning: boolean;
  busy: boolean;
  availability: Availability | null;
  availabilityChecking: boolean;
  appUpdate: { version: string; notes: string | null } | null;
  appUpdateInstalling: boolean;
  appUpdateError: string | null;

  t: (key: TKey, vars?: Record<string, string | number>) => string;
  lang: () => Lang;
  setScreen: (screen: Screen) => void;
  init: () => Promise<void>;
  refreshStatus: () => Promise<void>;
  refreshStrategies: () => Promise<void>;
  refreshAvailability: () => Promise<void>;
  recheckAvailability: () => Promise<void>;
  refreshVoiceMedia: () => Promise<void>;
  patchConfig: (patch: Partial<AppConfig>, silent?: boolean) => Promise<void>;
  connect: (strategy?: string) => Promise<void>;
  disconnect: () => Promise<void>;
  autoConnect: () => Promise<void>;
  testStrategy: (file: string) => Promise<void>;
  testAllStrategies: () => Promise<void>;
  runDiagnostics: () => Promise<void>;
  fixDiag: (fixId: string) => Promise<void>;
  toast: (kind: Toast["kind"], text: string) => void;
  dismissToast: (id: number) => void;
  pushLog: (entry: LogEntry) => void;
  clearLogs: () => void;
  setUpdateProgress: (p: UpdateProgress | null) => void;
  checkAppUpdate: (silent?: boolean) => Promise<"available" | "latest" | "error">;
  installAppUpdate: () => Promise<void>;
  dismissAppUpdate: () => void;
  ignoreAppUpdate: () => Promise<void>;
}

let toastId = 0;
let pendingUpdate: Update | null = null;
let availabilityInFlight = false;
let voiceMediaInFlight = false;

export const useStore = create<Store>((set, get) => ({
  initialized: false,
  screen: "home",
  config: null,
  status: null,
  strategies: [],
  connection: { phase: "idle", step: "", error: null },
  autoProgress: null,
  testProgress: null,
  updateProgress: null,
  toasts: [],
  logs: [],
  diagItems: [],
  diagRunning: false,
  busy: false,
  availability: null,
  availabilityChecking: false,
  appUpdate: null,
  appUpdateInstalling: false,
  appUpdateError: null,

  t: (key, vars) => translate(get().lang(), key, vars),
  lang: () => (get().config?.lang as Lang) ?? "ru",
  setScreen: (screen) => set({ screen }),

  init: async () => {
    if (get().initialized) return;
    set({ initialized: true });
    try {
      const config = await api.getConfig();
      set({ config });
      document.documentElement.classList.toggle("dark", config.theme === "dark");
      const [status, strategies] = await Promise.all([
        api.getStatus(),
        config.zapretDir ? api.listStrategies().catch(() => []) : Promise.resolve([]),
      ]);
      set({ status, strategies });
      const history = await api.getLogHistory().catch(() => []);
      const entries: LogEntry[] = history.map((line) => ({
        ts: Date.now(),
        level: "info",
        source: "history",
        message: line,
      }));
      set({ logs: entries.slice(-500) });
    } catch (e) {
      get().toast("bad", normalizeError(e).message);
    }

    void onEvent<FullStatus>("status", (status) => {
      const connection = get().connection;
      const running = status.service.state === "RUNNING" && status.service.winwsRunning;
      if (!running && get().availability !== null) {
        set({ availability: null });
      }
      const config = get().config;
      if (config && status.zapretDir !== config.zapretDir) {
        set({ config: { ...config, zapretDir: status.zapretDir } });
      }
      if (connection.phase === "error" && running) {
        set({ status, connection: { phase: "idle", step: "", error: null } });
      } else {
        set({ status });
      }
    });
    void onEvent<{ step: string; detail: string }>("connect-progress", (p) => {
      if (p.step === "done") {
        set({ connection: { phase: "idle", step: "done", error: null } });
      } else if (p.step === "error") {
        set({
          connection: {
            phase: "error",
            step: "error",
            error: { code: "service", message: p.detail },
          },
        });
      } else {
        set({ connection: { phase: "connecting", step: p.step, error: null } });
      }
    });
    void onEvent<ProgressEvent>("auto-progress", (p) => set({ autoProgress: p }));
    void onEvent<ProgressEvent>("test-progress", (p) => set({ testProgress: p }));
    void onEvent<UpdateProgress>("update-progress", (p) => set({ updateProgress: p }));
    void onEvent<Availability>("availability", (a) => set({ availability: a }));
    void onEvent<LogEntry>("app-log", (entry) => get().pushLog(entry));
    void onEvent("watchdog-gave-up", () => {
      get().toast("bad", get().t("home.watchdogPaused"));
      void get().refreshStatus();
    });
    void onEvent("dns-warning", () => {
      get().toast("warn", get().t("toast.dnsWarning"));
    });
    void onEvent("status-changed", () => {
      void get().refreshStatus();
    });
    // The startup probe may have fired before the listeners were registered;
    // ask for the current result explicitly when the service is already up.
    const current = get().status;
    if (
      current &&
      current.service.state === "RUNNING" &&
      current.service.winwsRunning
    ) {
      void api
        .getAvailability()
        .then((a) => set({ availability: a }))
        .catch(() => undefined);
    }
    // Ask about a new release on startup and periodically while the app runs.
    if (get().config?.autoUpdateCheck) {
      window.setTimeout(() => {
        void get().checkAppUpdate(true);
      }, 3000);
      window.setInterval(() => {
        void get().checkAppUpdate(true);
      }, 60 * 60 * 1000);
    }
  },

  refreshStatus: async () => {
    try {
      const status = await api.getStatus();
      set({ status });
    } catch {
      // status polling is best-effort
    }
  },

  refreshStrategies: async () => {
    try {
      const strategies = await api.listStrategies();
      set({ strategies });
    } catch {
      set({ strategies: [] });
    }
  },

  refreshAvailability: async () => {
    if (availabilityInFlight) return;
    availabilityInFlight = true;
    try {
      const availability = await api.getAvailability();
      set({ availability });
    } catch {
      // best-effort; the next status change will retry
    } finally {
      availabilityInFlight = false;
    }
  },

  recheckAvailability: async () => {
    if (availabilityInFlight) return;
    availabilityInFlight = true;
    // Grey out the badges while forcing a fresh probe of the current strategy.
    set({ availability: null, availabilityChecking: true });
    try {
      const availability = await api.getAvailability(true);
      set({ availability });
    } catch (e) {
      get().toast("bad", normalizeError(e).message);
    } finally {
      availabilityInFlight = false;
      set({ availabilityChecking: false });
    }
  },

  refreshVoiceMedia: async () => {
    if (voiceMediaInFlight || availabilityInFlight) return;
    voiceMediaInFlight = true;
    try {
      const media = await api.getVoiceMedia();
      set((state) =>
        state.availability
          ? { availability: { ...state.availability, discordVoice: media } }
          : {}
      );
    } catch {
      // Polling is best-effort; the next tick retries.
    } finally {
      voiceMediaInFlight = false;
    }
  },

  patchConfig: async (patch, silent) => {
    // Always merge into the freshest backend config: commands like
    // download_pack/set_zapret_dir mutate it server-side.
    let current: AppConfig;
    try {
      current = await api.getConfig();
    } catch {
      current = get().config as AppConfig;
    }
    if (!current) return;
    const next = { ...current, ...patch };
    try {
      const saved = await api.setConfig(next);
      set({ config: saved });
      document.documentElement.classList.toggle("dark", saved.theme === "dark");
      if (!silent) get().toast("ok", get().t("toast.settingsSaved"));
    } catch (e) {
      get().toast("bad", normalizeError(e).message);
    }
  },

  connect: async (strategy) => {
    set({
      connection: { phase: "connecting", step: "uac", error: null },
      busy: true,
      availability: null,
    });
    try {
      const status = await api.connect(strategy);
      set({ status, connection: { phase: "idle", step: "done", error: null } });
      get().toast(
        "ok",
        get().t("toast.connected", {
          strategy: status.service.strategy ?? strategy ?? "zapret",
        })
      );
    } catch (e) {
      const err = normalizeError(e);
      if (err.code === "busy") return;
      set({ connection: { phase: "error", step: "error", error: err } });
      if (err.code === "cancelled") get().toast("warn", get().t("toast.cancelled"));
    } finally {
      set({ busy: false, autoProgress: null, testProgress: null });
      void get().refreshStrategies();
      void get().refreshStatus();
    }
  },

  disconnect: async () => {
    set({ busy: true });
    try {
      const status = await api.disconnect();
      set({
        status,
        connection: { phase: "idle", step: "", error: null },
        availability: null,
      });
      get().toast("info", get().t("toast.disconnected"));
    } catch (e) {
      const err = normalizeError(e);
      set({ connection: { phase: "error", step: "error", error: err } });
    } finally {
      set({ busy: false });
      void get().refreshStatus();
    }
  },

  autoConnect: async () => {
    set({
      connection: { phase: "connecting", step: "install", error: null },
      busy: true,
      availability: null,
    });
    try {
      const status = await api.autoConnect();
      set({ status, connection: { phase: "idle", step: "done", error: null } });
      get().toast(
        "ok",
        get().t("toast.autoSelected", { name: status.service.strategy ?? "" })
      );
    } catch (e) {
      const err = normalizeError(e);
      set({ connection: { phase: "error", step: "error", error: err } });
      if (err.code === "op" && err.message === "noWorkingStrategy") {
        get().toast("bad", get().t("toast.noWorking"));
      } else if (err.code === "cancelled") {
        get().toast("warn", get().t("toast.cancelled"));
      }
    } finally {
      set({ busy: false, autoProgress: null });
      void get().refreshStrategies();
      void get().refreshStatus();
    }
  },

  testStrategy: async (file) => {
    set({ busy: true, testProgress: null });
    try {
      const result = await api.testStrategy(file);
      get().toast(
        result.passed ? "ok" : "warn",
        get().t(result.passed ? "toast.testPassed" : "toast.testFailed", {
          name: result.name,
        })
      );
    } catch (e) {
      const err = normalizeError(e);
      if (err.code !== "cancelled") get().toast("bad", err.message);
    } finally {
      set({ busy: false, testProgress: null });
      void get().refreshStrategies();
      void get().refreshStatus();
    }
  },

  testAllStrategies: async () => {
    set({ busy: true, testProgress: null });
    try {
      const results = await api.testAllStrategies();
      const passed = results.filter((r) => r.passed).length;
      get().toast(
        passed > 0 ? "info" : "warn",
        get().t("toast.allTested", { passed, total: results.length })
      );
    } catch (e) {
      const err = normalizeError(e);
      if (err.code !== "cancelled") get().toast("bad", err.message);
    } finally {
      set({ busy: false, testProgress: null });
      void get().refreshStrategies();
      void get().refreshStatus();
    }
  },

  runDiagnostics: async () => {
    set({ diagRunning: true });
    try {
      const items = await api.runDiagnostics();
      set({ diagItems: items });
    } catch (e) {
      get().toast("bad", normalizeError(e).message);
    } finally {
      set({ diagRunning: false });
    }
  },

  fixDiag: async (fixId) => {
    set({ diagRunning: true });
    try {
      const items = await api.fixDiag(fixId);
      set({ diagItems: items });
      get().toast("ok", get().t("common.done"));
    } catch (e) {
      get().toast("bad", normalizeError(e).message);
    } finally {
      set({ diagRunning: false });
      void get().refreshStatus();
    }
  },

  checkAppUpdate: async (silent = true) => {
    if (get().appUpdateInstalling) return "error";
    if (get().appUpdate) return "available";
    try {
      const update = await checkForUpdate();
      if (!update) return "latest";
      // Auto checks respect "don't remind me about this version"; a manual
      // check in Settings always shows the available update.
      if (silent && get().config?.ignoredUpdateVersion === update.version) {
        void update.close();
        return "latest";
      }
      if (pendingUpdate) void pendingUpdate.close();
      pendingUpdate = update;
      set({
        appUpdate: { version: update.version, notes: update.body ?? null },
        appUpdateError: null,
      });
      return "available";
    } catch (e) {
      if (!silent) get().toast("bad", normalizeError(e).message);
      return "error";
    }
  },

  installAppUpdate: async () => {
    const update = pendingUpdate;
    if (!update || get().appUpdateInstalling) return;
    if (get().busy) {
      get().toast("warn", get().t("common.busy"));
      return;
    }
    set({
      appUpdateInstalling: true,
      appUpdateError: null,
      updateProgress: { phase: "download", percent: 0, received: 0, total: 0 },
    });
    let total = 0;
    let received = 0;
    try {
      await update.download((event) => {
        if (event.event === "Started") {
          total = event.data.contentLength ?? 0;
          received = 0;
          set({
            updateProgress: { phase: "download", percent: 0, received, total },
          });
        } else if (event.event === "Progress") {
          received += event.data.chunkLength;
          const percent =
            total > 0 ? Math.min(100, Math.round((received / total) * 100)) : 0;
          set({
            updateProgress: { phase: "download", percent, received, total },
          });
        } else {
          set({
            updateProgress: {
              phase: "installing",
              percent: 100,
              received,
              total,
            },
          });
        }
      });
      // The installer runs non-elevated. Stop our persistent elevated helper
      // first, otherwise Restart Manager cannot close it and the installer
      // aborts with "no permission to close Zapret UI".
      await api.prepareForUpdate();
      await update.install({ restartAfterInstall: true });
      set({ appUpdateInstalling: false });
      get().toast("ok", get().t("toast.appUpdateInstalled"));
      await relaunch();
    } catch (e) {
      const err = normalizeError(e);
      set({ appUpdateInstalling: false, appUpdateError: err.message });
      get().toast("bad", err.message);
    }
  },

  dismissAppUpdate: () => {
    if (get().appUpdateInstalling) return;
    if (pendingUpdate) {
      void pendingUpdate.close();
      pendingUpdate = null;
    }
    set({ appUpdate: null, appUpdateError: null });
  },

  ignoreAppUpdate: async () => {
    const update = get().appUpdate;
    if (!update || get().appUpdateInstalling) return;
    await get().patchConfig({ ignoredUpdateVersion: update.version }, true);
    if (pendingUpdate) {
      void pendingUpdate.close();
      pendingUpdate = null;
    }
    set({ appUpdate: null, appUpdateError: null });
  },

  toast: (kind, text) => {
    const id = ++toastId;
    set({ toasts: [...get().toasts, { id, kind, text }] });
  },
  dismissToast: (id) => set({ toasts: get().toasts.filter((t) => t.id !== id) }),
  pushLog: (entry) => set({ logs: [...get().logs, entry].slice(-500) }),
  clearLogs: () => set({ logs: [] }),
  setUpdateProgress: (p) => set({ updateProgress: p }),
}));

export function errorText(
  t: (key: TKey, vars?: Record<string, string | number>) => string,
  err: AppErrorPayload
): string {
  const byMessage = t(`error.${err.message}` as TKey, { message: err.message });
  if (byMessage !== `error.${err.message}`) return byMessage;
  const byCode = t(`error.${err.code}` as TKey, { message: err.message });
  if (byCode !== `error.${err.code}`) return byCode;
  return err.message;
}
