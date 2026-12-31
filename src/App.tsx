import { useEffect } from "react";
import { AnimatePresence, motion } from "framer-motion";
import { useStore } from "./store";
import TitleBar from "./components/TitleBar";
import NavBar from "./components/NavBar";
import Toasts from "./components/Toasts";
import Modal from "./components/Modal";
import Home from "./screens/Home";
import Strategies from "./screens/Strategies";
import Monitor from "./screens/Monitor";
import Diagnostics from "./screens/Diagnostics";
import Settings from "./screens/Settings";
import Logs from "./screens/Logs";
import About from "./screens/About";
import Onboarding from "./screens/Onboarding";

export default function App() {
  const init = useStore((s) => s.init);
  const initialized = useStore((s) => s.initialized);
  const config = useStore((s) => s.config);
  const screen = useStore((s) => s.screen);
  const t = useStore((s) => s.t);
  const appUpdate = useStore((s) => s.appUpdate);
  const appUpdateInstalling = useStore((s) => s.appUpdateInstalling);
  const appUpdateError = useStore((s) => s.appUpdateError);
  const updateProgress = useStore((s) => s.updateProgress);
  const installAppUpdate = useStore((s) => s.installAppUpdate);
  const dismissAppUpdate = useStore((s) => s.dismissAppUpdate);
  const ignoreAppUpdate = useStore((s) => s.ignoreAppUpdate);

  useEffect(() => {
    void init();
  }, [init]);

  const showOnboarding =
    initialized && config !== null && (!config.zapretDir || !config.onboardingDone);

  const screens = {
    home: <Home />,
    strategies: <Strategies />,
    monitor: <Monitor />,
    diagnostics: <Diagnostics />,
    settings: <Settings />,
    logs: <Logs />,
    about: <About />,
  } as const;

  return (
    <div className="flex h-full flex-col">
      <TitleBar />
      <main className="relative flex-1 overflow-hidden">
        <AnimatePresence mode="wait">
          <motion.div
            key={screen}
            initial={{ opacity: 0, x: 12 }}
            animate={{ opacity: 1, x: 0 }}
            exit={{ opacity: 0, x: -12 }}
            transition={{ duration: 0.15 }}
            className="h-full overflow-y-auto px-4 pb-4"
          >
            {screens[screen]}
          </motion.div>
        </AnimatePresence>
      </main>
      <NavBar />
      <Toasts />
      <AnimatePresence>{showOnboarding && <Onboarding />}</AnimatePresence>
      <Modal
        open={appUpdate !== null}
        title={t("update.title")}
        onClose={() => {
          if (!appUpdateInstalling) dismissAppUpdate();
        }}
      >
        {appUpdate && (
          <div className="text-xs">
            <p className="leading-relaxed">
              {t("update.available", { version: appUpdate.version })}
            </p>
            {appUpdate.notes && (
              <div className="mt-3">
                <div className="mb-1 text-[11px] font-semibold uppercase tracking-wide text-slate-500 dark:text-slate-400">
                  {t("update.whatsNew")}
                </div>
                <pre className="max-h-36 overflow-auto whitespace-pre-wrap rounded-lg bg-black/5 p-2 font-sans text-[11px] leading-relaxed dark:bg-white/5">
                  {appUpdate.notes}
                </pre>
              </div>
            )}
            {appUpdateInstalling && (
              <div className="mt-3">
                <p className="mb-1 text-[11px] text-slate-400">
                  {updateProgress?.phase === "installing"
                    ? t("update.installing")
                    : t("update.downloading")}{" "}
                  {updateProgress?.percent ?? 0}%
                </p>
                <div className="h-1 overflow-hidden rounded-full bg-black/10 dark:bg-white/10">
                  <div
                    className="h-full bg-accent transition-all"
                    style={{ width: `${updateProgress?.percent ?? 0}%` }}
                  />
                </div>
              </div>
            )}
            {appUpdateError && (
              <p className="mt-2 break-words text-bad">{appUpdateError}</p>
            )}
            <div className="mt-4 flex justify-end gap-2">
              <button
                className="btn-ghost px-2"
                disabled={appUpdateInstalling}
                onClick={() => void ignoreAppUpdate()}
              >
                {t("update.skip")}
              </button>
              <button
                className="btn-ghost"
                disabled={appUpdateInstalling}
                onClick={dismissAppUpdate}
              >
                {t("update.later")}
              </button>
              <button
                className="btn-primary"
                disabled={appUpdateInstalling}
                onClick={() => void installAppUpdate()}
              >
                {appUpdateInstalling
                  ? `${
                      updateProgress?.phase === "installing"
                        ? t("update.installing")
                        : t("update.downloading")
                    } ${updateProgress?.percent ?? 0}%`
                  : t("update.install")}
              </button>
            </div>
          </div>
        )}
      </Modal>
    </div>
  );
}
