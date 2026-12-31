export interface ServiceStatus {
  installed: boolean;
  state: string;
  strategy: string | null;
  startType: string | null;
  binPath: string | null;
  winwsRunning: boolean;
  winwsPid: number | null;
  uptimeSince: number | null;
  windivertState: string | null;
  windivert14State: string | null;
}

export interface VoiceMedia {
  /** true = audio packets moving, false = voice connected but media failed, null = not tested. */
  status: boolean | null;
  reason: string;
  audioPacketsSent: number;
  audioPacketsFailed: number;
  bytesSent: number;
  bytesReceived: number;
  rttMs: number | null;
  sampleAgeMs: number | null;
}

export interface Availability {
  youtube: boolean;
  /** Discord website over HTTPS. */
  discord: boolean;
  /** Actual Discord voice media flow from RTC logs. */
  discordVoice: VoiceMedia;
}

export interface GameFilter {
  mode: "disabled" | "all" | "tcp" | "udp";
  tcpRange: string;
  udpRange: string;
}

export interface EngineSettings {
  gameFilter: GameFilter;
  youtubeWsMode: string;
  checkUpdates: boolean;
  ipsetMode: string;
}

export interface PathWarning {
  code: string;
  detail: string;
}

export interface FullStatus {
  service: ServiceStatus;
  engine: EngineSettings | null;
  localVersion: string | null;
  pathWarnings: PathWarning[];
  zapretDir: string | null;
  watchdogPaused: boolean;
}

export interface WatchdogConfig {
  enabled: boolean;
  maxRetries: number;
  autoSwitch: boolean;
  intervalSecs: number;
}

export interface AppConfig {
  zapretDir: string | null;
  theme: "dark" | "light";
  lang: "ru" | "en";
  closeToTray: boolean;
  startMinimized: boolean;
  autostartGui: boolean;
  serviceAutoStart: boolean;
  removeOnDisconnect: boolean;
  autoUpdateCheck: boolean;
  favorites: string[];
  lastStrategy: string | null;
  connectedSince: number | null;
  ignoredUpdateVersion: string | null;
  perfBoost: boolean;
  perfPriority: "normal" | "aboveNormal" | "high";
  perfEcoQos: boolean;
  perfPCores: boolean;
  perfThreads: boolean;
  perfIo: boolean;
  perfSkipCore0: boolean;
  watchdog: WatchdogConfig;
  onboardingDone: boolean;
}

export interface TargetResult {
  name: string;
  kind: string;
  ok: boolean;
  detail: string;
  ms: number;
}

export interface StrategyTestResult {
  name: string;
  passed: boolean;
  started: boolean;
  dnsBlocked: boolean;
  urlOk: number;
  urlTotal: number;
  targets: TargetResult[];
  testedAt: number;
  signature: string;
  source: string;
  error: string | null;
}

export interface StrategyView {
  file: string;
  name: string;
  tags: string[];
  favorite: boolean;
  test: StrategyTestResult | null;
}

export interface DiagItem {
  id: string;
  severity: "ok" | "warn" | "bad";
  detail: string;
  fixable: boolean;
  fixId: string | null;
  destructive: boolean;
}

export interface PackVersionInfo {
  localVersion: string | null;
  remoteVersion: string | null;
  updateAvailable: boolean;
}

export interface HostsDiff {
  current: string;
  remote: string;
  needsUpdate: boolean;
}

export interface ListFile {
  name: string;
  size: number;
  modified: number | null;
}

export interface FakeFile {
  name: string;
  sha256: string;
}

export interface ActiveFakes {
  discord: string | null;
  game: string | null;
  available: FakeFile[];
}

export interface LogEntry {
  ts: number;
  level: string;
  source: string;
  message: string;
}

export interface AppErrorPayload {
  code: string;
  message: string;
}

export interface ProgressEvent {
  index: number;
  total: number;
  name: string;
  phase: string;
  passed?: boolean;
}

export interface UpdateProgress {
  phase: string;
  percent: number;
  received?: number;
  total?: number;
}

export interface UpdateOutcome {
  version: string;
  reinstalledStrategy: string | null;
}

export type Screen =
  | "home"
  | "strategies"
  | "monitor"
  | "diagnostics"
  | "settings"
  | "logs"
  | "about";

export interface TrafficProcess {
  pid: number;
  name: string;
  up: number;
  down: number;
  rateUp: number;
  rateDown: number;
}

export interface TrafficSnapshot {
  timestampMs: number;
  uptimeSecs: number;
  totalUp: number;
  totalDown: number;
  rateUp: number;
  rateDown: number;
  processes: TrafficProcess[];
}
