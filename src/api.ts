import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type {
  ActiveFakes,
  AppConfig,
  AppErrorPayload,
  DiagItem,
  EngineSettings,
  FullStatus,
  GameFilter,
  HostsDiff,
  ListFile,
  PackVersionInfo,
  StrategyTestResult,
  StrategyView,
  TrafficSnapshot,
  UpdateOutcome,
  Availability,
  VoiceMedia,
} from "./types";

export function normalizeError(e: unknown): AppErrorPayload {
  if (e && typeof e === "object" && "code" in e && "message" in e) {
    return e as AppErrorPayload;
  }
  return { code: "other", message: String(e) };
}

export async function call<T>(
  cmd: string,
  args?: Record<string, unknown>
): Promise<T> {
  try {
    return await invoke<T>(cmd, args);
  } catch (e) {
    throw normalizeError(e);
  }
}

export const api = {
  getConfig: () => call<AppConfig>("get_config"),
  setConfig: (config: AppConfig) => call<AppConfig>("set_config", { config }),
  getStatus: () => call<FullStatus>("get_status"),
  getAvailability: (force = false) =>
    call<Availability>("get_availability", { force }),
  getVoiceMedia: () => call<VoiceMedia>("get_voice_media"),
  startTrafficMonitor: () => call<void>("start_traffic_monitor"),
  stopTrafficMonitor: () => call<void>("stop_traffic_monitor"),
  getTrafficStats: () => call<TrafficSnapshot | null>("get_traffic_stats"),
  validateFolder: (path: string) =>
    call<{ valid: boolean; warnings: { code: string; detail: string }[] }>(
      "validate_zapret_folder",
      { path }
    ),
  setZapretDir: (path: string) => call<FullStatus>("set_zapret_dir", { path }),
  downloadPack: () => call<FullStatus>("download_pack"),
  listStrategies: () => call<StrategyView[]>("list_strategies"),
  connect: (strategy?: string) =>
    call<FullStatus>("connect", { strategy: strategy ?? null }),
  disconnect: () => call<FullStatus>("disconnect"),
  removeServices: () => call<FullStatus>("remove_services"),
  autoConnect: () => call<FullStatus>("auto_connect"),
  testStrategy: (file: string) =>
    call<StrategyTestResult>("test_strategy", { file }),
  runPsTests: () => call<StrategyTestResult[]>("run_ps_tests"),
  testAllStrategies: () => call<StrategyTestResult[]>("test_all_strategies"),
  cancelOperation: () => call<void>("cancel_operation"),
  getEngineSettings: () => call<EngineSettings>("get_engine_settings"),
  setGameFilter: (gameFilter: GameFilter) =>
    call<EngineSettings>("set_game_filter", { gameFilter }),
  setYoutubeWs: (mode: string) =>
    call<EngineSettings>("set_youtube_ws", { mode }),
  setCheckUpdates: (enabled: boolean) =>
    call<EngineSettings>("set_check_updates", { enabled }),
  setIpsetMode: (mode: string) =>
    call<EngineSettings>("set_ipset_mode", { mode }),
  getFakes: () => call<ActiveFakes>("get_fakes"),
  replaceFake: (kind: string, name: string) =>
    call<ActiveFakes>("replace_fake", { kind, name }),
  runDiagnostics: () => call<DiagItem[]>("run_diagnostics"),
  fixDiag: (fixId: string) => call<DiagItem[]>("fix_diag", { fixId }),
  checkPackUpdate: () => call<PackVersionInfo>("check_pack_update"),
  updatePack: () => call<UpdateOutcome>("update_pack"),
  updateIpset: () => call<EngineSettings>("update_ipset"),
  getHostsDiff: () => call<HostsDiff>("get_hosts_diff"),
  applyHosts: (content: string) => call<void>("apply_hosts", { content }),
  getTestCache: () => call<StrategyTestResult[]>("get_test_cache"),
  importBat: (path: string) => call<StrategyView[]>("import_bat", { path }),
  clearDiscordCache: () => call<DiagItem[]>("clear_discord_cache"),
  getLogHistory: () => call<string[]>("get_log_history"),
  openLogsFolder: () => call<void>("open_logs_folder"),
  listFiles: () => call<ListFile[]>("list_files"),
  openListFile: (name: string) => call<void>("open_list_file", { name }),
  openUrl: (url: string) => call<void>("open_url", { url }),
  getAppVersion: () => call<string>("get_app_version"),
  prepareForUpdate: () => call<void>("prepare_for_update"),
  restartStrategy: () => call<FullStatus>("restart_strategy"),
};

export function onEvent<T>(
  event: string,
  handler: (payload: T) => void
): Promise<UnlistenFn> {
  return listen<T>(event, (e) => handler(e.payload));
}
