import { useEffect, useMemo, useState } from "react";
import { Activity, Play, Square, ArrowUp, ArrowDown } from "lucide-react";
import { api, normalizeError } from "../api";
import { useStore } from "../store";
import type { TrafficSnapshot } from "../types";

function formatBytes(n: number): string {
  if (!Number.isFinite(n) || n <= 0) return "0 Б";
  const units = ["Б", "КБ", "МБ", "ГБ", "ТБ"];
  let value = n;
  let index = 0;
  while (value >= 1024 && index < units.length - 1) {
    value /= 1024;
    index += 1;
  }
  return `${value.toFixed(index === 0 ? 0 : 1)} ${units[index]}`;
}

function formatRate(n: number): string {
  return `${formatBytes(n)}/с`;
}

const friendlyNames: Record<string, string> = {
  "Discord.exe": "Discord",
  "DiscordPTB.exe": "Discord PTB",
  "DiscordCanary.exe": "Discord Canary",
  "chrome.exe": "Google Chrome",
  "msedge.exe": "Microsoft Edge",
  "firefox.exe": "Firefox",
  "opera.exe": "Opera",
  "browser.exe": "Яндекс Браузер",
  "Telegram.exe": "Telegram",
  "steam.exe": "Steam",
  "steamwebhelper.exe": "Steam Web Helper",
  "explorer.exe": "Проводник",
  "svchost.exe": "System (svchost)",
  "System": "System",
  "unknown": "Не определено",
  "PID 0": "Не определено",
};

function displayName(name: string): string {
  return friendlyNames[name] ?? friendlyNames[name.toLowerCase()] ?? name;
}

export default function Monitor() {
  const t = useStore((s) => s.t);
  const toast = useStore((s) => s.toast);
  const [running, setRunning] = useState(false);
  const [starting, setStarting] = useState(false);
  const [stats, setStats] = useState<TrafficSnapshot | null>(null);

  useEffect(() => {
    if (!running) return;
    let cancelled = false;
    const poll = async () => {
      try {
        const value = await api.getTrafficStats();
        if (!cancelled) setStats(value);
      } catch {
        // best effort while the monitor helper is starting
      }
    };
    void poll();
    const timer = window.setInterval(poll, 1000);
    return () => {
      cancelled = true;
      window.clearInterval(timer);
    };
  }, [running]);

  // Stop the sniffer when leaving the monitor screen so it does not consume
  // CPU in the background.
  useEffect(
    () => () => {
      void api.stopTrafficMonitor().catch(() => undefined);
    },
    []
  );

  const start = async () => {
    setStarting(true);
    setStats(null);
    try {
      await api.startTrafficMonitor();
      setRunning(true);
    } catch (e) {
      toast("bad", normalizeError(e).message);
    } finally {
      setStarting(false);
    }
  };

  const stop = async () => {
    try {
      await api.stopTrafficMonitor();
    } catch {
      // ignore
    }
    setRunning(false);
    setStats(null);
  };

  const processes = useMemo(() => stats?.processes ?? [], [stats]);
  const maxProcessBytes = useMemo(
    () => Math.max(1, ...processes.map((p) => p.up + p.down)),
    [processes]
  );

  return (
    <div className="pt-3">
      <div className="mb-2 flex items-center justify-between">
        <h2 className="text-base font-semibold">{t("monitor.title")}</h2>
        {running ? (
          <button
            className="btn-ghost px-2 py-1 text-xs"
            onClick={() => void stop()}
          >
            <Square size={13} />
            {t("monitor.stop")}
          </button>
        ) : (
          <button
            className="btn-primary px-2 py-1 text-xs"
            disabled={starting}
            onClick={() => void start()}
          >
            <Play size={13} />
            {starting ? t("monitor.starting") : t("monitor.start")}
          </button>
        )}
      </div>

      {!running && (
        <div className="card text-xs leading-relaxed text-slate-500 dark:text-slate-400">
          {t("monitor.hint")}
        </div>
      )}

      {running && (
        <>
          <div className="grid grid-cols-2 gap-2">
            <div className="card py-3">
              <div className="flex items-center gap-1.5 text-[10px] uppercase tracking-wide text-slate-500 dark:text-slate-400">
                <ArrowUp size={12} className="text-ok" />
                {t("monitor.sent")}
              </div>
              <div className="mt-1 text-base font-semibold">
                {formatBytes(stats?.totalUp ?? 0)}
              </div>
              <div className="text-[11px] text-slate-500 dark:text-slate-400">
                {formatRate(stats?.rateUp ?? 0)}
              </div>
            </div>
            <div className="card py-3">
              <div className="flex items-center gap-1.5 text-[10px] uppercase tracking-wide text-slate-500 dark:text-slate-400">
                <ArrowDown size={12} className="text-accent" />
                {t("monitor.received")}
              </div>
              <div className="mt-1 text-base font-semibold">
                {formatBytes(stats?.totalDown ?? 0)}
              </div>
              <div className="text-[11px] text-slate-500 dark:text-slate-400">
                {formatRate(stats?.rateDown ?? 0)}
              </div>
            </div>
          </div>

          <h3 className="section-title">{t("monitor.processes")}</h3>
          {!stats && (
            <div className="card flex items-center gap-2 text-xs text-slate-400">
              <Activity size={14} className="animate-pulse" />
              {t("monitor.waiting")}
            </div>
          )}
          {stats && processes.length === 0 && (
            <div className="card text-xs text-slate-400">
              {t("monitor.empty")}
            </div>
          )}
          {stats && processes.length > 0 && (
            <div className="flex flex-col gap-1.5 pb-2">
              {processes.map((p) => {
                const total = p.up + p.down;
                const share = Math.max(2, Math.round((total / maxProcessBytes) * 100));
                const isDiscord = p.name.toLowerCase().startsWith("discord");
                return (
                  <div
                    key={`${p.pid}-${p.name}`}
                    className={`card py-2 ${
                      isDiscord ? "border-accent/50" : ""
                    }`}
                  >
                    <div className="flex items-center justify-between gap-2 text-xs">
                      <span className="min-w-0 truncate font-medium">
                        {displayName(p.name)}
                        <span className="ml-1.5 font-mono text-[10px] font-normal text-slate-400">
                          {p.pid > 0 ? `PID ${p.pid}` : ""}
                        </span>
                      </span>
                      <span className="shrink-0 text-[11px] text-slate-500 dark:text-slate-400">
                        ↑ {formatRate(p.rateUp)} · ↓ {formatRate(p.rateDown)}
                      </span>
                    </div>
                    <div className="mt-1.5 h-1 overflow-hidden rounded-full bg-black/10 dark:bg-white/10">
                      <div
                        className="h-full rounded-full bg-accent"
                        style={{ width: `${share}%` }}
                      />
                    </div>
                    <div className="mt-1 flex justify-between text-[10px] text-slate-400">
                      <span>
                        ↑ {formatBytes(p.up)} · ↓ {formatBytes(p.down)}
                      </span>
                      <span>{formatBytes(total)}</span>
                    </div>
                  </div>
                );
              })}
            </div>
          )}
          <p className="pb-2 text-[10px] leading-snug text-slate-400">
            {t("monitor.note")}
          </p>
        </>
      )}
    </div>
  );
}
