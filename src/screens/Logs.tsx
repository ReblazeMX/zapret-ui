import { useState } from "react";
import { FolderOpen, Trash2 } from "lucide-react";
import { api } from "../api";
import { useStore } from "../store";

const levelColor: Record<string, string> = {
  info: "text-slate-500 dark:text-slate-400",
  warn: "text-warn",
  error: "text-bad",
  debug: "text-slate-400",
};

export default function Logs() {
  const t = useStore((s) => s.t);
  const logs = useStore((s) => s.logs);
  const clearLogs = useStore((s) => s.clearLogs);
  const [level, setLevel] = useState("all");

  const filtered =
    level === "all" ? logs : logs.filter((l) => l.level === level);

  return (
    <div className="flex h-full flex-col pt-3">
      <div className="mb-2 flex items-center justify-between">
        <h2 className="text-base font-semibold">{t("logs.title")}</h2>
        <div className="flex items-center gap-1.5">
          <select
            className="select w-auto py-1 text-xs"
            value={level}
            onChange={(e) => setLevel(e.target.value)}
          >
            <option value="all">{t("logs.all")}</option>
            <option value="info">info</option>
            <option value="warn">warn</option>
            <option value="error">error</option>
          </select>
          <button
            className="btn-ghost px-2 py-1 text-xs"
            title={t("logs.clear")}
            onClick={clearLogs}
          >
            <Trash2 size={13} />
          </button>
          <button
            className="btn-ghost px-2 py-1 text-xs"
            title={t("common.openFolder")}
            onClick={() => void api.openLogsFolder()}
          >
            <FolderOpen size={13} />
          </button>
        </div>
      </div>
      <div className="card flex-1 overflow-y-auto p-2 font-mono text-[10px] leading-relaxed">
        {filtered.length === 0 && (
          <p className="p-3 text-center text-slate-400">{t("logs.empty")}</p>
        )}
        {filtered.map((l, i) => (
          <div key={i} className="break-words px-1 py-px">
            <span className="text-slate-400">
              {new Date(l.ts).toLocaleTimeString()}
            </span>{" "}
            <span className={levelColor[l.level] ?? ""}>
              [{l.level}/{l.source}]
            </span>{" "}
            <span className="select-text">{l.message}</span>
          </div>
        ))}
      </div>
    </div>
  );
}
