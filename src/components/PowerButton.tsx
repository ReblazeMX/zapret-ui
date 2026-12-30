import { motion } from "framer-motion";
import { Power } from "lucide-react";

export type PowerState = "off" | "connecting" | "on" | "error";

const palette: Record<PowerState, { ring: string; glow: string; icon: string }> = {
  off: {
    ring: "border-slate-300 dark:border-slate-600",
    glow: "",
    icon: "text-slate-400 dark:text-slate-500",
  },
  connecting: {
    ring: "border-warn",
    glow: "shadow-glow-warn",
    icon: "text-warn",
  },
  on: {
    ring: "border-ok",
    glow: "shadow-glow-ok",
    icon: "text-ok",
  },
  error: {
    ring: "border-bad",
    glow: "shadow-glow-bad",
    icon: "text-bad",
  },
};

export default function PowerButton({
  state,
  disabled,
  onClick,
}: {
  state: PowerState;
  disabled?: boolean;
  onClick: () => void;
}) {
  const colors = palette[state];
  return (
    <div className="relative flex h-[180px] w-[180px] items-center justify-center">
      {state === "connecting" && (
        <motion.div
          className="absolute inset-0 rounded-full border-2 border-dashed border-warn"
          animate={{ rotate: 360 }}
          transition={{ duration: 2.4, repeat: Infinity, ease: "linear" }}
        />
      )}
      {state === "on" && (
        <motion.div
          className="absolute inset-1 rounded-full border border-ok/40"
          animate={{ scale: [1, 1.06, 1], opacity: [0.7, 0.25, 0.7] }}
          transition={{ duration: 2.6, repeat: Infinity, ease: "easeInOut" }}
        />
      )}
      <motion.button
        whileTap={disabled ? undefined : { scale: 0.95 }}
        disabled={disabled}
        onClick={onClick}
        className={`relative flex h-[156px] w-[156px] items-center justify-center rounded-full border-4 bg-card transition-colors dark:bg-card-dark ${colors.ring} ${colors.glow} ${
          disabled ? "cursor-not-allowed opacity-70" : "cursor-pointer"
        }`}
      >
        <motion.div
          animate={
            state === "connecting"
              ? { opacity: [1, 0.45, 1] }
              : { opacity: 1 }
          }
          transition={
            state === "connecting"
              ? { duration: 1.1, repeat: Infinity, ease: "easeInOut" }
              : { duration: 0.2 }
          }
        >
          <Power size={58} strokeWidth={2.2} className={colors.icon} />
        </motion.div>
      </motion.button>
    </div>
  );
}
