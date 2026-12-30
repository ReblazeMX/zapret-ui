import { useEffect } from "react";
import { AnimatePresence, motion } from "framer-motion";
import { useStore } from "./store";
import TitleBar from "./components/TitleBar";
import NavBar from "./components/NavBar";
import Toasts from "./components/Toasts";
import Home from "./screens/Home";
import Strategies from "./screens/Strategies";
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

  useEffect(() => {
    void init();
  }, [init]);

  const showOnboarding =
    initialized && config !== null && (!config.zapretDir || !config.onboardingDone);

  const screens = {
    home: <Home />,
    strategies: <Strategies />,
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
    </div>
  );
}
