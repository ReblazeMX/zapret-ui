import { useEffect } from "react";
import { AnimatePresence, motion } from "framer-motion";
import { CheckCircle2, AlertTriangle, XCircle, Info } from "lucide-react";
import { useStore, type Toast } from "../store";

const icons = {
  ok: <CheckCircle2 size={15} className="shrink-0 text-ok" />,
  warn: <AlertTriangle size={15} className="shrink-0 text-warn" />,
  bad: <XCircle size={15} className="shrink-0 text-bad" />,
  info: <Info size={15} className="shrink-0 text-accent" />,
};

function ToastItem({ toast }: { toast: Toast }) {
  const dismiss = useStore((s) => s.dismissToast);
  useEffect(() => {
    const timer = setTimeout(() => dismiss(toast.id), 4500);
    return () => clearTimeout(timer);
  }, [toast.id, dismiss]);

  return (
    <motion.button
      layout
      initial={{ opacity: 0, y: 16 }}
      animate={{ opacity: 1, y: 0 }}
      exit={{ opacity: 0, y: 8 }}
      onClick={() => dismiss(toast.id)}
      className="card pointer-events-auto flex w-full items-start gap-2 py-2.5 text-left text-xs shadow-lg"
    >
      {icons[toast.kind]}
      <span className="leading-snug">{toast.text}</span>
    </motion.button>
  );
}

export default function Toasts() {
  const toasts = useStore((s) => s.toasts);
  return (
    <div className="pointer-events-none fixed bottom-16 left-3 right-3 z-50 flex flex-col gap-2">
      <AnimatePresence>
        {toasts.slice(-3).map((toast) => (
          <ToastItem key={toast.id} toast={toast} />
        ))}
      </AnimatePresence>
    </div>
  );
}
