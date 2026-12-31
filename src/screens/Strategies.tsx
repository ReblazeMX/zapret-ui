import { useMemo, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { Star, FlaskConical, Zap, Upload, XCircle, Terminal, ShieldCheck } from "lucide-react";
import TestBadge from "../components/TestBadge";
import Modal from "../components/Modal";
import { api, normalizeError } from "../api";
import { useStore, errorText } from "../store";
import type { StrategyTestResult, StrategyView } from "../types";

export default function Strategies() {
  const t = useStore((s) => s.t);
  const strategies = useStore((s) => s.strategies);
  const config = useStore((s) => s.config);
  const busy = useStore((s) => s.busy);
  const autoProgress = useStore((s) => s.autoProgress);
  const testProgress = useStore((s) => s.testProgress);
  const connect = useStore((s) => s.connect);
  const autoConnect = useStore((s) => s.autoConnect);
  const testStrategy = useStore((s) => s.testStrategy);
  const testAllStrategies = useStore((s) => s.testAllStrategies);
  const patchConfig = useStore((s) => s.patchConfig);
  const refreshStrategies = useStore((s) => s.refreshStrategies);
  const toast = useStore((s) => s.toast);

  const [query, setQuery] = useState("");
  const [tag, setTag] = useState<string | null>(null);
  const [favOnly, setFavOnly] = useState(false);
  const [details, setDetails] = useState<StrategyTestResult | null>(null);
  const [testingFile, setTestingFile] = useState<string | null>(null);
  const [psRunning, setPsRunning] = useState(false);

  const allTags = useMemo(() => {
    const set = new Set<string>();
    strategies.forEach((s) => s.tags.forEach((x) => set.add(x)));
    return [...set].sort();
  }, [strategies]);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    return strategies.filter((s) => {
      if (favOnly && !s.favorite) return false;
      if (tag && !s.tags.includes(tag)) return false;
      if (q && !s.name.toLowerCase().includes(q)) return false;
      return true;
    });
  }, [strategies, query, tag, favOnly]);

  const toggleFavorite = (s: StrategyView) => {
    if (!config) return;
    const favorites = s.favorite
      ? config.favorites.filter((f) => f !== s.file)
      : [...config.favorites, s.file];
    void patchConfig({ favorites }, true).then(refreshStrategies);
  };

  const runTest = async (file: string) => {
    setTestingFile(file);
    await testStrategy(file);
    setTestingFile(null);
  };

  const runPsTests = async () => {
    setPsRunning(true);
    try {
      const results = await api.runPsTests();
      const passed = results.filter((r) => r.passed).length;
      toast("info", `test zapret.ps1: ${passed}/${results.length} OK`);
      await refreshStrategies();
    } catch (e) {
      toast("bad", errorText(t, normalizeError(e)));
    } finally {
      setPsRunning(false);
    }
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
        void refreshStrategies();
      } catch (e) {
        toast("bad", normalizeError(e).message);
      }
    }
  };

  return (
    <div className="pt-3">
      <div className="mb-2 flex items-center justify-between">
        <h2 className="text-base font-semibold">{t("strategies.title")}</h2>
        <div className="flex gap-1.5">
          <button
            className="btn-ghost px-2 py-1 text-xs"
            disabled={busy || psRunning}
            title="test zapret.ps1"
            onClick={() => void runPsTests()}
          >
            <Terminal size={13} className={psRunning ? "animate-pulse text-warn" : ""} />
            PS1
          </button>
          <button className="btn-ghost px-2 py-1 text-xs" onClick={() => void importBat()}>
            <Upload size={13} />
            {t("strategies.import")}
          </button>
        </div>
      </div>

      <input
        className="input"
        placeholder={t("strategies.searchPlaceholder")}
        value={query}
        onChange={(e) => setQuery(e.target.value)}
      />

      <div className="mt-2 flex flex-wrap gap-1.5">
        <button
          onClick={() => setTag(null)}
          className={`rounded-full px-2.5 py-1 text-[11px] font-medium ${
            tag === null
              ? "bg-accent text-white"
              : "bg-black/5 text-slate-600 dark:bg-white/10 dark:text-slate-300"
          }`}
        >
          {t("strategies.allTags")}
        </button>
        <button
          onClick={() => setFavOnly(!favOnly)}
          className={`flex items-center gap-1 rounded-full px-2.5 py-1 text-[11px] font-medium ${
            favOnly
              ? "bg-warn text-white"
              : "bg-black/5 text-slate-600 dark:bg-white/10 dark:text-slate-300"
          }`}
        >
          <Star size={11} />
          {t("strategies.favorites")}
        </button>
        {allTags.map((x) => (
          <button
            key={x}
            onClick={() => setTag(tag === x ? null : x)}
            className={`rounded-full px-2.5 py-1 text-[11px] font-medium ${
              tag === x
                ? "bg-accent text-white"
                : "bg-black/5 text-slate-600 dark:bg-white/10 dark:text-slate-300"
            }`}
          >
            {x}
          </button>
        ))}
      </div>

      <button
        className="card mt-3 flex w-full items-center gap-3 border-accent/40 text-left"
        disabled={busy && !autoProgress}
        onClick={() => {
          if (!autoProgress) void autoConnect();
        }}
      >
        <span className="flex h-9 w-9 shrink-0 items-center justify-center rounded-full bg-accent/15 text-accent">
          <Zap size={17} />
        </span>
        <span className="min-w-0 flex-1">
          <span className="block text-sm font-semibold">{t("strategies.auto")}</span>
          <span className="block truncate text-[11px] text-slate-500 dark:text-slate-400">
            {autoProgress
              ? t("strategies.autoProgress", {
                  index: autoProgress.index + 1,
                  total: autoProgress.total,
                  name: autoProgress.name,
                })
              : t("strategies.autoHint")}
          </span>
        </span>
        {autoProgress && (
          <span
            className="shrink-0 text-bad"
            title={t("common.cancel")}
            onClick={async (e) => {
              e.stopPropagation();
              await api.cancelOperation();
            }}
          >
            <XCircle size={18} />
          </span>
        )}
      </button>
      {autoProgress && (
        <div className="mt-1 h-1 overflow-hidden rounded-full bg-black/10 dark:bg-white/10">
          <div
            className="h-full bg-accent transition-all"
            style={{
              width: `${((autoProgress.index + (autoProgress.phase === "done" ? 1 : 0.5)) / Math.max(1, autoProgress.total)) * 100}%`,
            }}
          />
        </div>
      )}

      <button
        className="btn-ghost mt-2 w-full text-xs"
        disabled={busy}
        onClick={() => void testAllStrategies()}
      >
        <ShieldCheck size={14} />
        {t("strategies.checkAvailability")}
      </button>

      <div className="mt-3 flex flex-col gap-2 pb-2">
        {filtered.length === 0 && (
          <p className="py-6 text-center text-xs text-slate-400">
            {t("strategies.noResults")}
          </p>
        )}
        {filtered.map((s) => (
          <div key={s.file} className="card flex items-center gap-2 py-2.5">
            <button
              onClick={() => toggleFavorite(s)}
              title={t("strategies.favorite")}
              className={`shrink-0 ${
                s.favorite ? "text-warn" : "text-slate-300 dark:text-slate-600"
              }`}
            >
              <Star size={15} fill={s.favorite ? "currentColor" : "none"} />
            </button>
            <button
              className="min-w-0 flex-1 text-left"
              disabled={busy}
              onClick={() => void connect(s.file)}
            >
              <span className="block truncate text-sm font-medium">{s.name}</span>
              {s.tags.length > 0 && (
                <span className="mt-0.5 flex flex-wrap gap-1">
                  {s.tags.map((x) => (
                    <span
                      key={x}
                      className="rounded bg-accent/10 px-1 py-px text-[9px] font-semibold text-accent"
                    >
                      {x}
                    </span>
                  ))}
                </span>
              )}
            </button>
            <TestBadge
              test={s.test}
              onClick={s.test ? () => setDetails(s.test) : undefined}
            />
            <button
              className="btn-ghost shrink-0 px-1.5 py-1 text-xs"
              title={t("strategies.test")}
              disabled={busy}
              onClick={() => void runTest(s.file)}
            >
              <FlaskConical
                size={14}
                className={testingFile === s.file ? "animate-pulse text-warn" : ""}
              />
            </button>
          </div>
        ))}
      </div>

      {testProgress && (
        <div className="fixed bottom-16 left-4 right-4 z-30 card py-2 text-xs text-warn">
          {t("strategies.testing")} {testProgress.name} (
          {testProgress.index + 1}/{testProgress.total})
        </div>
      )}

      <Modal
        open={details !== null}
        title={t("strategies.testDetails")}
        onClose={() => setDetails(null)}
      >
        {details && (
          <div className="text-xs">
            <div className="mb-2 flex items-center justify-between">
              <span className="font-semibold">{details.name}</span>
              <span className="text-slate-400">
                {details.source === "ps1"
                  ? t("strategies.sourcePs1")
                  : t("strategies.sourceNative")}
              </span>
            </div>
            {details.error && (
              <p className="mb-2 text-bad">{details.error}</p>
            )}
            {details.dnsBlocked && (
              <p className="mb-2 text-warn">{t("toast.dnsWarning")}</p>
            )}
            <div className="flex flex-col gap-1">
              {details.targets.map((x) => (
                <div
                  key={x.name}
                  className="flex items-center justify-between rounded-lg bg-black/5 px-2 py-1 dark:bg-white/5"
                >
                  <span>{x.name}</span>
                  <span className={x.ok ? "text-ok" : "text-bad"}>
                    {x.ok ? "✓" : "✗"} {x.detail}
                    {x.ms > 0 ? ` · ${x.ms} ms` : ""}
                  </span>
                </div>
              ))}
              {details.targets.length === 0 && (
                <p className="text-slate-400">
                  {details.urlOk}/{details.urlTotal} HTTP OK
                </p>
              )}
            </div>
          </div>
        )}
      </Modal>
    </div>
  );
}
