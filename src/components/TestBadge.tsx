import { Check, X, HelpCircle } from "lucide-react";
import type { StrategyTestResult } from "../types";
import { useStore } from "../store";

export function formatTime(ts: number): string {
  const d = new Date(ts * 1000);
  return d.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
}

export default function TestBadge({
  test,
  onClick,
}: {
  test: StrategyTestResult | null;
  onClick?: () => void;
}) {
  const t = useStore((s) => s.t);
  const ratio =
    test && test.urlTotal > 0 ? ` (${test.urlOk}/${test.urlTotal})` : "";
  const content = !test ? (
    <span className="flex items-center gap-1 text-slate-400" title={t("strategies.unknown")}>
      <HelpCircle size={13} />
      <span className="text-[10px]">?</span>
    </span>
  ) : test.passed ? (
    <span
      className="flex items-center gap-1 text-ok"
      title={`${t("strategies.works")}${ratio}`}
    >
      <Check size={13} strokeWidth={3} />
      <span className="text-[10px]">{formatTime(test.testedAt)}</span>
    </span>
  ) : (
    <span
      className="flex items-center gap-1 text-bad"
      title={`${t("strategies.fails")}${ratio}`}
    >
      <X size={13} strokeWidth={3} />
      <span className="text-[10px]">{formatTime(test.testedAt)}</span>
    </span>
  );

  if (onClick) {
    return (
      <button onClick={onClick} className="rounded-md px-1 py-0.5 hover:bg-black/5 dark:hover:bg-white/10">
        {content}
      </button>
    );
  }
  return <span className="px-1">{content}</span>;
}
