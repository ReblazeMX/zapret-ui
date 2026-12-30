import { getCurrentWindow } from "@tauri-apps/api/window";
import { ChevronDown, Info, Minus, Shield, X } from "lucide-react";
import { useStore } from "../store";

export default function TitleBar() {
  const t = useStore((s) => s.t);
  const setScreen = useStore((s) => s.setScreen);
  const win = getCurrentWindow();

  return (
    <header
      data-tauri-drag-region
      className="flex h-10 shrink-0 items-center justify-between border-b border-edge px-3 dark:border-edge-dark"
    >
      <div className="pointer-events-none flex items-center gap-2">
        <Shield size={15} className="text-accent" />
        <span className="text-sm font-semibold">Zapret UI</span>
      </div>
      <div className="flex items-center gap-0.5">
        <button
          className="rounded-lg p-1.5 text-slate-500 hover:bg-black/5 dark:text-slate-400 dark:hover:bg-white/10"
          title={t("nav.about")}
          onClick={() => setScreen("about")}
        >
          <Info size={14} />
        </button>
        <button
          className="rounded-lg p-1.5 text-slate-500 hover:bg-black/5 dark:text-slate-400 dark:hover:bg-white/10"
          title={t("titlebar.minimize")}
          onClick={() => void win.minimize()}
        >
          <Minus size={14} />
        </button>
        <button
          className="rounded-lg p-1.5 text-slate-500 hover:bg-black/5 dark:text-slate-400 dark:hover:bg-white/10"
          title={t("titlebar.toTray")}
          onClick={() => void win.hide()}
        >
          <ChevronDown size={14} />
        </button>
        <button
          className="rounded-lg p-1.5 text-slate-500 hover:bg-bad/10 hover:text-bad"
          title={t("titlebar.close")}
          onClick={() => void win.close()}
        >
          <X size={14} />
        </button>
      </div>
    </header>
  );
}
