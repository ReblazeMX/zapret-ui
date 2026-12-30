import { useEffect, useState } from "react";
import {
  CheckCircle2,
  AlertTriangle,
  XCircle,
  RefreshCw,
  Wrench,
} from "lucide-react";
import Modal from "../components/Modal";
import { useStore } from "../store";
import type { DiagItem } from "../types";
import type { TKey } from "../i18n";

function baseId(id: string): string {
  return id.startsWith("conflict:") ? "conflict" : id;
}

function itemTitle(t: (k: TKey, v?: Record<string, string | number>) => string, item: DiagItem): string {
  if (item.id.startsWith("conflict:")) {
    return t("diag.conflict", { name: item.id.slice("conflict:".length) });
  }
  return t(`diag.${baseId(item.id)}` as TKey);
}

function itemText(t: (k: TKey, v?: Record<string, string | number>) => string, item: DiagItem): string {
  const key = `diag.${baseId(item.id)}.${item.severity}` as TKey;
  return t(key, {
    detail: item.detail,
    name: item.id.startsWith("conflict:") ? item.id.slice("conflict:".length) : "",
  });
}

const severityIcon = {
  ok: <CheckCircle2 size={16} className="shrink-0 text-ok" />,
  warn: <AlertTriangle size={16} className="shrink-0 text-warn" />,
  bad: <XCircle size={16} className="shrink-0 text-bad" />,
};

export default function Diagnostics() {
  const t = useStore((s) => s.t);
  const items = useStore((s) => s.diagItems);
  const running = useStore((s) => s.diagRunning);
  const runDiagnostics = useStore((s) => s.runDiagnostics);
  const fixDiag = useStore((s) => s.fixDiag);
  const [confirm, setConfirm] = useState<DiagItem | null>(null);
  const [fixing, setFixing] = useState<string | null>(null);

  useEffect(() => {
    if (items.length === 0) void runDiagnostics();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const doFix = async (item: DiagItem) => {
    if (!item.fixId) return;
    setFixing(item.fixId);
    await fixDiag(item.fixId);
    setFixing(null);
    setConfirm(null);
  };

  const problems = items.filter((i) => i.severity !== "ok");
  const passed = items.filter((i) => i.severity === "ok");

  return (
    <div className="pt-3">
      <div className="mb-3 flex items-center justify-between">
        <h2 className="text-base font-semibold">{t("diag.title")}</h2>
        <button
          className="btn-ghost px-2 py-1 text-xs"
          disabled={running}
          onClick={() => void runDiagnostics()}
        >
          <RefreshCw size={13} className={running ? "animate-spin" : ""} />
          {running ? t("diag.running") : t("diag.run")}
        </button>
      </div>

      {items.length > 0 && problems.length === 0 && (
        <div className="card mb-2 flex items-center gap-2 text-xs text-ok">
          <CheckCircle2 size={15} />
          {t("diag.allGood")}
        </div>
      )}

      <div className="flex flex-col gap-2 pb-2">
        {[...problems, ...passed].map((item) => (
          <div key={item.id} className="card py-2.5">
            <div className="flex items-start gap-2">
              {severityIcon[item.severity]}
              <div className="min-w-0 flex-1">
                <div className="text-xs font-semibold">{itemTitle(t, item)}</div>
                <div className="mt-0.5 text-[11px] leading-snug text-slate-500 dark:text-slate-400">
                  {itemText(t, item)}
                </div>
              </div>
              {item.fixable && item.severity !== "ok" && (
                <button
                  className="btn-ghost shrink-0 px-2 py-1 text-[11px]"
                  disabled={running || fixing !== null}
                  onClick={() =>
                    item.destructive ? setConfirm(item) : void doFix(item)
                  }
                >
                  <Wrench size={12} className={fixing === item.fixId ? "animate-spin" : ""} />
                  {fixing === item.fixId ? t("diag.fixing") : t("diag.fix")}
                </button>
              )}
            </div>
          </div>
        ))}
      </div>

      <Modal
        open={confirm !== null}
        title={t("common.confirm")}
        onClose={() => setConfirm(null)}
      >
        <p className="text-xs leading-relaxed">{t("diag.fixConfirm")}</p>
        <div className="mt-4 flex justify-end gap-2">
          <button className="btn-ghost" onClick={() => setConfirm(null)}>
            {t("common.cancel")}
          </button>
          <button
            className="btn-danger"
            onClick={() => confirm && void doFix(confirm)}
          >
            {t("common.confirm")}
          </button>
        </div>
      </Modal>
    </div>
  );
}
