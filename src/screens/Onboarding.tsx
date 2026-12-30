import { useState } from "react";
import { motion } from "framer-motion";
import { open } from "@tauri-apps/plugin-dialog";
import {
  Shield,
  Download,
  FolderOpen,
  KeyRound,
  ShieldAlert,
  Globe,
  Zap,
} from "lucide-react";
import { api, normalizeError } from "../api";
import { useStore } from "../store";

export default function Onboarding() {
  const t = useStore((s) => s.t);
  const config = useStore((s) => s.config);
  const patchConfig = useStore((s) => s.patchConfig);
  const refreshStatus = useStore((s) => s.refreshStatus);
  const refreshStrategies = useStore((s) => s.refreshStrategies);
  const autoConnect = useStore((s) => s.autoConnect);
  const updateProgress = useStore((s) => s.updateProgress);
  const autoProgress = useStore((s) => s.autoProgress);
  const toast = useStore((s) => s.toast);

  const [step, setStep] = useState(config?.zapretDir ? 1 : 0);
  const [downloading, setDownloading] = useState(false);
  const [runningAuto, setRunningAuto] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const finish = async () => {
    await patchConfig({ onboardingDone: true }, true);
  };

  const download = async () => {
    setDownloading(true);
    setError(null);
    try {
      await api.downloadPack();
      await refreshStatus();
      await refreshStrategies();
      setStep(1);
    } catch (e) {
      const err = normalizeError(e);
      setError(
        err.code === "badZapretDir"
          ? t("onboarding.pathWarning", { codes: "cyrillic/onedrive" })
          : err.message
      );
    } finally {
      setDownloading(false);
    }
  };

  const pickFolder = async () => {
    const picked = await open({ directory: true, multiple: false });
    if (typeof picked !== "string") return;
    setError(null);
    try {
      const checkResult = await api.validateFolder(picked);
      if (!checkResult.valid) {
        setError(t("settings.folderInvalid"));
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
      setStep(1);
    } catch (e) {
      setError(normalizeError(e).message);
    }
  };

  const runAuto = async () => {
    setRunningAuto(true);
    await autoConnect();
    setRunningAuto(false);
    await finish();
  };

  const defaultPath = "%LOCALAPPDATA%\\ZapretUI\\zapret";

  return (
    <motion.div
      initial={{ opacity: 0 }}
      animate={{ opacity: 1 }}
      exit={{ opacity: 0 }}
      className="fixed inset-0 z-50 flex flex-col bg-surface px-6 py-8 dark:bg-surface-dark"
    >
      <div className="flex items-center gap-2">
        <Shield size={20} className="text-accent" />
        <span className="text-sm font-bold">Zapret UI</span>
        <span className="ml-auto text-[11px] text-slate-400">{step + 1}/5</span>
      </div>

      <div className="mt-6 flex-1 overflow-y-auto">
        {step === 0 && (
          <div>
            <h2 className="text-lg font-bold">{t("onboarding.welcome")}</h2>
            <p className="mt-2 text-xs leading-relaxed text-slate-500 dark:text-slate-400">
              {t("onboarding.intro")}
            </p>
            <button
              className="btn-primary mt-5 w-full"
              disabled={downloading}
              onClick={() => void download()}
            >
              <Download size={15} />
              {downloading
                ? `${t("onboarding.downloading")} ${updateProgress?.percent ?? 0}%`
                : t("onboarding.download")}
            </button>
            <p className="mt-1 text-center text-[10px] text-slate-400">
              {t("onboarding.downloadHint", { path: defaultPath })}
            </p>
            {downloading && updateProgress && (
              <div className="mt-2 h-1 overflow-hidden rounded-full bg-black/10 dark:bg-white/10">
                <div
                  className="h-full bg-accent transition-all"
                  style={{ width: `${updateProgress.percent}%` }}
                />
              </div>
            )}
            <button
              className="btn-ghost mt-4 w-full"
              disabled={downloading}
              onClick={() => void pickFolder()}
            >
              <FolderOpen size={15} />
              {t("onboarding.pickFolder")}
            </button>
            <p className="mt-1 text-center text-[10px] text-slate-400">
              {t("onboarding.pickFolderHint")}
            </p>
            {error && <p className="mt-3 text-xs text-bad">{error}</p>}
          </div>
        )}

        {step === 1 && (
          <div>
            <span className="flex h-12 w-12 items-center justify-center rounded-2xl bg-accent/15">
              <KeyRound size={24} className="text-accent" />
            </span>
            <h2 className="mt-3 text-lg font-bold">{t("onboarding.uacTitle")}</h2>
            <p className="mt-2 text-xs leading-relaxed text-slate-500 dark:text-slate-400">
              {t("onboarding.uacText")}
            </p>
          </div>
        )}

        {step === 2 && (
          <div>
            <span className="flex h-12 w-12 items-center justify-center rounded-2xl bg-warn/15">
              <ShieldAlert size={24} className="text-warn" />
            </span>
            <h2 className="mt-3 text-lg font-bold">{t("onboarding.avTitle")}</h2>
            <p className="mt-2 text-xs leading-relaxed text-slate-500 dark:text-slate-400">
              {t("onboarding.avText")}
            </p>
          </div>
        )}

        {step === 3 && (
          <div>
            <span className="flex h-12 w-12 items-center justify-center rounded-2xl bg-ok/15">
              <Globe size={24} className="text-ok" />
            </span>
            <h2 className="mt-3 text-lg font-bold">{t("onboarding.dnsTitle")}</h2>
            <p className="mt-2 text-xs leading-relaxed text-slate-500 dark:text-slate-400">
              {t("onboarding.dnsText")}
            </p>
          </div>
        )}

        {step === 4 && (
          <div>
            <span className="flex h-12 w-12 items-center justify-center rounded-2xl bg-accent/15">
              <Zap size={24} className="text-accent" />
            </span>
            <h2 className="mt-3 text-lg font-bold">{t("onboarding.autoTitle")}</h2>
            <p className="mt-2 text-xs leading-relaxed text-slate-500 dark:text-slate-400">
              {t("onboarding.autoText")}
            </p>
            {runningAuto && autoProgress && (
              <p className="mt-3 text-xs text-warn">
                {t("strategies.autoProgress", {
                  index: autoProgress.index + 1,
                  total: autoProgress.total,
                  name: autoProgress.name,
                })}
              </p>
            )}
            <button
              className="btn-primary mt-5 w-full"
              disabled={runningAuto}
              onClick={() => void runAuto()}
            >
              <Zap size={15} />
              {t("onboarding.runAuto")}
            </button>
            <button
              className="btn-ghost mt-2 w-full"
              disabled={runningAuto}
              onClick={() => void finish()}
            >
              {t("common.skip")}
            </button>
          </div>
        )}
      </div>

      {step >= 1 && step <= 3 && (
        <div className="flex gap-2 pt-4">
          <button className="btn-ghost flex-1" onClick={() => void finish()}>
            {t("common.skip")}
          </button>
          <button className="btn-primary flex-1" onClick={() => setStep(step + 1)}>
            {t("common.next")}
          </button>
        </div>
      )}
    </motion.div>
  );
}
