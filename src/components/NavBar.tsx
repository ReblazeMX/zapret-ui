import { Power, List, Activity, Stethoscope, Settings, ScrollText } from "lucide-react";
import { useStore } from "../store";
import type { Screen } from "../types";
import type { TKey } from "../i18n";

const items: { screen: Screen; icon: typeof Power; label: TKey }[] = [
  { screen: "home", icon: Power, label: "nav.home" },
  { screen: "strategies", icon: List, label: "nav.strategies" },
  { screen: "monitor", icon: Activity, label: "nav.monitor" },
  { screen: "diagnostics", icon: Stethoscope, label: "nav.diagnostics" },
  { screen: "settings", icon: Settings, label: "nav.settings" },
  { screen: "logs", icon: ScrollText, label: "nav.logs" },
];

export default function NavBar() {
  const screen = useStore((s) => s.screen);
  const setScreen = useStore((s) => s.setScreen);
  const t = useStore((s) => s.t);

  return (
    <nav className="flex h-14 shrink-0 items-stretch border-t border-edge dark:border-edge-dark">
      {items.map(({ screen: s, icon: Icon, label }) => {
        const active = screen === s;
        return (
          <button
            key={s}
            onClick={() => setScreen(s)}
            className={`flex flex-1 flex-col items-center justify-center gap-0.5 text-[10px] transition-colors ${
              active
                ? "text-accent"
                : "text-slate-500 hover:text-slate-700 dark:text-slate-400 dark:hover:text-slate-200"
            }`}
          >
            <Icon size={17} strokeWidth={active ? 2.4 : 2} />
            <span>{t(label)}</span>
          </button>
        );
      })}
    </nav>
  );
}
