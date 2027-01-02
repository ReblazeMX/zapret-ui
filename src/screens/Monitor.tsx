import { useEffect, useState } from "react";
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

function formatDuration(seconds: number): string {
  const s = Math.max(0, Math.floor(seconds));
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const sec = s % 60;
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${pad(h)}:${pad(m)}:${pad(sec)}`;
}

interface HistoryPoint {
  ts: number;
  up: number;
  down: number;
}

export default function Monitor() {
  const t = useStore((s) => s.t);
  const toast = useStore((s) => s.toast);
  const [running, setRunning] = useState(false);
  const [starting, setStarting] = useState(false);
  const [stats, setStats] = useState<TrafficSnapshot | null>(null);
  const [history, setHistory] = useState<HistoryPoint[]>([]);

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

  useEffect(() => {
    if (!running || !stats) return;
    setHistory((prev) => {
      if (prev.length > 0 && prev[prev.length - 1].ts === stats.timestampMs) {
        return prev;
      }
      return [
        ...prev.slice(-59),
        { ts: stats.timestampMs, up: stats.rateUp, down: stats.rateDown },
      ];
    });
  }, [stats, running]);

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
    setHistory([]);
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
    setHistory([]);
  };

  const chartWidth = 600;
  const chartHeight = 150;
  const padY = 8;
  const maxRate = Math.max(1, ...history.map((p) => Math.max(p.up, p.down)));
  const xOf = (index: number) =>
    history.length <= 1
      ? 0
      : (index / (history.length - 1)) * chartWidth;
  const yOf = (value: number) =>
    chartHeight - padY - (value / maxRate) * (chartHeight - padY * 2);
  const linePath = (key: "up" | "down") =>
    history
      .map(
        (point, index) =>
          `${index === 0 ? "M" : "L"}${xOf(index).toFixed(1)},${yOf(point[key]).toFixed(1)}`
      )
      .join(" ");
  const areaPath = (key: "up" | "down") =>
    history.length === 0
      ? ""
      : `${linePath(key)} L${xOf(history.length - 1).toFixed(1)},${chartHeight} L${xOf(0).toFixed(1)},${chartHeight} Z`;

  const total = (stats?.totalUp ?? 0) + (stats?.totalDown ?? 0);
  const totalRate = (stats?.rateUp ?? 0) + (stats?.rateDown ?? 0);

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
              <div className="text-[11px] text-ok">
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
              <div className="text-[11px] text-accent">
                {formatRate(stats?.rateDown ?? 0)}
              </div>
            </div>
          </div>

          <div className="card mt-2 flex items-center justify-between gap-2 py-2 text-[11px]">
            <span className="text-slate-500 dark:text-slate-400">
              {t("monitor.total")}: <b className="text-slate-700 dark:text-slate-200">{formatBytes(total)}</b>
            </span>
            <span className="text-slate-500 dark:text-slate-400">
              {t("monitor.totalRate")}: <b className="text-slate-700 dark:text-slate-200">{formatRate(totalRate)}</b>
            </span>
            <span className="font-mono text-slate-500 dark:text-slate-400">
              {formatDuration(stats?.uptimeSecs ?? 0)}
            </span>
          </div>

          <div className="mt-3 flex items-end justify-between gap-2">
            <h3 className="section-title mb-0">{t("monitor.graph")}</h3>
            <span className="text-[10px] text-slate-400">
              {t("monitor.maxRate", { rate: formatRate(maxRate) })}
            </span>
          </div>
          <div className="card pb-2 pt-2">
            <div className="mb-1 flex items-center gap-3 text-[10px] text-slate-500 dark:text-slate-400">
              <span className="flex items-center gap-1">
                <span className="h-1.5 w-3 rounded-full bg-ok" />
                {t("monitor.legendUp")}
              </span>
              <span className="flex items-center gap-1">
                <span className="h-1.5 w-3 rounded-full bg-accent" />
                {t("monitor.legendDown")}
              </span>
            </div>
            {history.length === 0 && (
              <div className="flex h-28 items-center gap-2 text-xs text-slate-400">
                <Activity size={14} className="animate-pulse" />
                {t("monitor.waiting")}
              </div>
            )}
            {history.length > 0 && (
              <svg
                viewBox={`0 0 ${chartWidth} ${chartHeight}`}
                preserveAspectRatio="none"
                className="h-28 w-full overflow-visible"
                role="img"
                aria-label={t("monitor.graph")}
              >
                {[0, 0.5, 1].map((fraction) => (
                  <line
                    key={fraction}
                    x1={0}
                    x2={chartWidth}
                    y1={padY + (chartHeight - padY * 2) * fraction}
                    y2={padY + (chartHeight - padY * 2) * fraction}
                    className="stroke-slate-200/70 dark:stroke-white/10"
                    strokeWidth={1}
                    vectorEffect="non-scaling-stroke"
                  />
                ))}
                <path
                  d={areaPath("down")}
                  className="text-accent"
                  fill="currentColor"
                  fillOpacity={0.12}
                />
                <path
                  d={areaPath("up")}
                  className="text-ok"
                  fill="currentColor"
                  fillOpacity={0.12}
                />
                <path
                  d={linePath("down")}
                  className="text-accent"
                  fill="none"
                  stroke="currentColor"
                  strokeWidth={2}
                  vectorEffect="non-scaling-stroke"
                />
                <path
                  d={linePath("up")}
                  className="text-ok"
                  fill="none"
                  stroke="currentColor"
                  strokeWidth={2}
                  vectorEffect="non-scaling-stroke"
                />
              </svg>
            )}
          </div>

          <p className="mt-2 pb-2 text-[10px] leading-snug text-slate-400">
            {t("monitor.note")}
          </p>
        </>
      )}
    </div>
  );
}
