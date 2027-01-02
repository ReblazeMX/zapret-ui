import { useEffect, useState } from "react";
import { Stethoscope, ChevronRight, AlertTriangle, CheckCircle2 } from "lucide-react";
import PowerButton, { type PowerState } from "../components/PowerButton";
import TestBadge from "../components/TestBadge";
import { useStore, errorText } from "../store";
import type { TKey } from "../i18n";

function formatDuration(seconds: number): string {
  const s = Math.max(0, Math.floor(seconds));
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const sec = s % 60;
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${pad(h)}:${pad(m)}:${pad(sec)}`;
}

function formatBytes(n: number): string {
  if (!Number.isFinite(n) || n <= 0) return "0 Б";
  const units = ["Б", "КБ", "МБ", "ГБ"];
  let value = n;
  let index = 0;
  while (value >= 1024 && index < units.length - 1) {
    value /= 1024;
    index += 1;
  }
  return `${value.toFixed(index === 0 ? 0 : 1)} ${units[index]}`;
}

function voiceHintKey(reason: string): TKey {
  switch (reason) {
    case "media_ok":
      return "home.voiceMediaOk";
    case "no_call":
      return "home.voiceNoCall";
    case "connecting":
      return "home.voiceConnecting";
    case "waiting_for_media":
    case "waiting_for_audio":
      return "home.voiceWaiting";
    case "no_logs":
      return "home.voiceNoLogs";
    case "last_call_ok":
      return "home.voiceLastOk";
    case "last_call_failed":
      return "home.voiceLastFailed";
    case "last_call_no_audio":
      return "home.voiceLastNoAudio";
    case "preflight_ok":
      return "home.voicePreflightOk";
    case "preflight_failed":
      return "home.voicePreflightFailed";
    default:
      return "home.voiceFailed";
  }
}

export default function Home() {
  const t = useStore((s) => s.t);
  const status = useStore((s) => s.status);
  const connection = useStore((s) => s.connection);
  const busy = useStore((s) => s.busy);
  const autoProgress = useStore((s) => s.autoProgress);
  const strategies = useStore((s) => s.strategies);
  const connect = useStore((s) => s.connect);
  const disconnect = useStore((s) => s.disconnect);
  const setScreen = useStore((s) => s.setScreen);
  const availability = useStore((s) => s.availability);
  const refreshAvailability = useStore((s) => s.refreshAvailability);
  const recheckAvailability = useStore((s) => s.recheckAvailability);
  const refreshVoiceMedia = useStore((s) => s.refreshVoiceMedia);

  const [now, setNow] = useState(() => Date.now() / 1000);
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now() / 1000), 1000);
    return () => clearInterval(timer);
  }, []);

  const service = status?.service;
  const running = service?.state === "RUNNING" && service?.winwsRunning;
  const connecting = connection.phase === "connecting" || (busy && autoProgress !== null);
  // While a connection is being established (or the service is running but
  // availability has not been probed yet), both badges stay grey instead of
  // falling back to stale cached test results.
  const checkingAvailability = connecting || (running && availability === null);
  useEffect(() => {
    if (running && !connecting && availability === null) {
      void refreshAvailability();
    }
  }, [running, connecting, availability, refreshAvailability]);
  // Voice media can only be verified while the user is actually in a call.
  // Poll the lightweight voice-only command so the badge turns green/red as
  // Discord's RTC counters update, without re-running YouTube HTTPS probes.
  const hasAvailability = availability !== null;
  useEffect(() => {
    if (!running || connecting || !hasAvailability) return;
    const timer = window.setInterval(() => {
      void refreshVoiceMedia();
    }, 4000);
    return () => window.clearInterval(timer);
  }, [running, connecting, hasAvailability, refreshVoiceMedia]);

  const powerState: PowerState = connecting
    ? "connecting"
    : connection.phase === "error"
      ? "error"
      : running
        ? "on"
        : "off";

  const strategyName = service?.strategy ?? t("home.noStrategy");

  const current = strategies.find(
    (s) => s.name === service?.strategy || s.file === `${service?.strategy}.bat`
  );

  const stateLabel: TKey =
    powerState === "on"
      ? "status.protected"
      : powerState === "connecting"
        ? "status.connecting"
        : powerState === "error"
          ? "status.error"
          : "status.disconnected";

  const uptime =
    running && service?.uptimeSince
      ? formatDuration(now - service.uptimeSince)
      : "00:00:00";

  const targetOk = (names: string[]): boolean | null => {
    if (!current?.test || current.test.targets.length === 0) return null;
    const found = current.test.targets.filter((x) => names.includes(x.name));
    if (found.length === 0) return null;
    return found.some((x) => x.ok);
  };
  const youtube = checkingAvailability
    ? null
    : availability?.youtube ?? targetOk(["YouTubeWeb", "YouTubeShort"]);
  const discord = checkingAvailability
    ? null
    : availability?.discord ?? targetOk(["DiscordMain", "DiscordGateway"]);
  const voiceMedia = checkingAvailability
    ? null
    : (availability?.discordVoice ?? null);
  // Voice has no HTTPS fallback: null means "not checked".
  const discordVoice = checkingAvailability
    ? null
    : (voiceMedia?.status ?? null);
  const voiceReasonText = voiceMedia
    ? t(voiceHintKey(voiceMedia.reason))
    : t("home.discordVoiceUnknown");
  let voiceHint = voiceReasonText;
  if (
    voiceMedia &&
    voiceMedia.sampleAgeMs !== null &&
    (voiceMedia.sampleAgeMs <= 40000 ||
      voiceMedia.reason.startsWith("last_call_"))
  ) {
    voiceHint += `\n${t("home.voiceMediaStats", {
      sent: voiceMedia.audioPacketsSent,
      recv: formatBytes(voiceMedia.bytesReceived),
    })}`;
  }

  const availabilityBadge = (label: string, ok: boolean | null, hint?: string) => (
    <span
      title={hint}
      className={`flex items-center gap-1 rounded-full px-2.5 py-1 text-[11px] font-medium ${
        ok === null
          ? "bg-slate-200/60 text-slate-500 dark:bg-slate-700/40 dark:text-slate-400"
          : ok
            ? "bg-ok/10 text-ok"
            : "bg-bad/10 text-bad"
      }`}
    >
      <span
        className={`h-1.5 w-1.5 rounded-full ${
          ok === null ? "bg-slate-400" : ok ? "bg-ok" : "bg-bad"
        } ${ok === null && checkingAvailability ? "animate-pulse" : ""}`}
      />
      {label}
    </span>
  );

  return (
    <div className="flex flex-col items-center pt-4">
      <PowerButton
        state={powerState}
        disabled={busy && !connecting}
        onClick={() => {
          if (connecting) return;
          if (running) void disconnect();
          else void connect();
        }}
      />

      <div className="mt-3 text-center">
        <div
          className={`text-lg font-semibold ${
            powerState === "on"
              ? "text-ok"
              : powerState === "connecting"
                ? "text-warn"
                : powerState === "error"
                  ? "text-bad"
                  : "text-slate-500 dark:text-slate-400"
          }`}
        >
          {t(stateLabel)}
        </div>
        <div className="mt-0.5 text-xs text-slate-500 dark:text-slate-400">
          {running
            ? t("home.statusLine", {
                state: t(stateLabel),
                strategy: strategyName ?? "",
                time: uptime,
              })
            : connecting && connection.step
              ? t(`connect.${connection.step}` as TKey)
              : t("home.connectHint")}
        </div>
        {connecting && autoProgress && (
          <div className="mt-1 text-xs text-warn">
            {t("strategies.autoProgress", {
              index: autoProgress.index + 1,
              total: autoProgress.total,
              name: autoProgress.name,
            })}
          </div>
        )}
      </div>

      {status?.watchdogPaused && (
        <div className="card mt-4 flex w-full items-start gap-2 border-warn/40 text-xs">
          <AlertTriangle size={15} className="mt-0.5 shrink-0 text-warn" />
          <div>
            <div className="font-semibold">{t("home.watchdogPaused")}</div>
            <div className="mt-0.5 text-slate-500 dark:text-slate-400">
              {t("home.watchdogPausedHint")}
            </div>
            <button
              className="btn-ghost mt-2 px-2 py-1 text-xs"
              onClick={() => setScreen("diagnostics")}
            >
              <Stethoscope size={13} />
              {t("nav.diagnostics")}
            </button>
          </div>
        </div>
      )}

      {connection.phase === "error" && connection.error && (
        <div className="card mt-4 w-full border-bad/40 text-xs">
          <div className="font-semibold text-bad">{t("connect.error")}</div>
          <div className="mt-1 leading-snug text-slate-600 dark:text-slate-300">
            {errorText(t, connection.error)}
          </div>
          <div className="mt-2 flex gap-2">
            <button
              className="btn-ghost px-2 py-1 text-xs"
              onClick={() => setScreen("diagnostics")}
            >
              <Stethoscope size={13} />
              {t("nav.diagnostics")}
            </button>
            <button
              className="btn-primary px-2 py-1 text-xs"
              onClick={() => void connect()}
            >
              {t("common.retry")}
            </button>
          </div>
        </div>
      )}

      <div className="card mt-4 w-full">
        <div className="flex items-center justify-between">
          <div className="min-w-0">
            <div className="text-[10px] uppercase tracking-wide text-slate-500 dark:text-slate-400">
              {t("home.currentStrategy")}
            </div>
            <div className="truncate text-sm font-semibold">
              {strategyName ?? t("home.noStrategy")}
            </div>
            {current && current.tags.length > 0 && (
              <div className="mt-1 flex flex-wrap gap-1">
                {current.tags.map((tag) => (
                  <span
                    key={tag}
                    className="rounded-md bg-accent/10 px-1.5 py-0.5 text-[10px] font-medium text-accent"
                  >
                    {tag}
                  </span>
                ))}
              </div>
            )}
          </div>
          <div className="flex shrink-0 items-center gap-1">
            <button
              className="rounded-lg p-1.5 text-slate-500 hover:bg-black/5 disabled:cursor-not-allowed disabled:opacity-40 dark:text-slate-400 dark:hover:bg-white/10"
              title={t("home.checkCurrent")}
              disabled={!running || busy || checkingAvailability}
              onClick={() => void recheckAvailability()}
            >
              <CheckCircle2
                size={16}
                className={checkingAvailability ? "animate-pulse text-warn" : ""}
              />
            </button>
            <button
              className="btn-ghost shrink-0 px-2 py-1 text-xs"
              onClick={() => setScreen("strategies")}
            >
              {t("home.change")}
              <ChevronRight size={13} />
            </button>
          </div>
        </div>
        <div className="mt-3 flex flex-wrap items-center gap-2">
          {availabilityBadge(t("home.youtube"), youtube)}
          {availabilityBadge(
            t("home.discord"),
            discord,
            t("home.discordWebHint")
          )}
          {availabilityBadge(
            t("home.discordVoice"),
            discordVoice,
            voiceHint
          )}
          {current?.test && <TestBadge test={current.test} />}
        </div>
        {!checkingAvailability &&
          voiceMedia &&
          (discordVoice !== true ||
            voiceMedia.reason.startsWith("last_call_") ||
            voiceMedia.reason.startsWith("preflight_")) && (
            <p className="mt-2 text-[10px] leading-snug text-slate-400">
              {voiceReasonText}
            </p>
          )}
      </div>

      {!service?.installed && status?.zapretDir && (
        <p className="mt-3 text-center text-[11px] text-slate-400">
          {t("status.notInstalled")}
        </p>
      )}
    </div>
  );
}
