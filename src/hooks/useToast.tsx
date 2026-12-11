import { createContext, useCallback, useContext, useMemo, useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { AlertCircle, Bell, CheckCircle2, X } from "lucide-react";

type Kind = "success" | "error" | "info";

interface ToastItem {
  id: number;
  kind: Kind;
  text: string;
}

interface Toaster {
  success: (text: string) => void;
  error: (text: string) => void;
  info: (text: string) => void;
}

const ToastContext = createContext<Toaster | null>(null);

const DURATION: Record<Kind, number> = { success: 3500, error: 8000, info: 6000 };
const MAX_VISIBLE = 4;

export function ToastProvider({ children }: { children: ReactNode }) {
  const { t } = useTranslation();
  const [items, setItems] = useState<ToastItem[]>([]);
  const next = useRef<number>(1);

  const dismiss = useCallback((id: number) => {
    setItems((cur) => cur.filter((x) => x.id !== id));
  }, []);

  const push = useCallback(
    (kind: Kind, text: string) => {
      const id = next.current++;
      setItems((cur) => [...cur, { id, kind, text }].slice(-MAX_VISIBLE));
      window.setTimeout(() => dismiss(id), DURATION[kind]);
    },
    [dismiss],
  );

  const toaster = useMemo<Toaster>(
    () => ({ success: (text) => push("success", text), error: (text) => push("error", text), info: (text) => push("info", text) }),
    [push],
  );

  return (
    <ToastContext.Provider value={toaster}>
      {children}
      <div className="toasts" role="region" aria-label={t("toast.region")}>
        {items.map((x) => (
          <div
            key={x.id}
            className={`toast toast--${x.kind}`}
            role={x.kind === "error" ? "alert" : "status"}
            aria-live={x.kind === "error" ? "assertive" : "polite"}
          >
            {x.kind === "error" ? (
              <AlertCircle size={15} aria-hidden="true" />
            ) : x.kind === "info" ? (
              <Bell size={15} aria-hidden="true" />
            ) : (
              <CheckCircle2 size={15} aria-hidden="true" />
            )}
            <span className="toast-text">{x.text}</span>
            <button
              type="button"
              className="icon-btn"
              aria-label={t("toast.dismiss")}
              title={t("toast.dismiss")}
              onClick={() => dismiss(x.id)}
            >
              <X size={13} aria-hidden="true" />
            </button>
          </div>
        ))}
      </div>
    </ToastContext.Provider>
  );
}

export function useToast(): Toaster {
  const ctx = useContext(ToastContext);
  if (ctx === null) throw new Error("useToast hors de ToastProvider");
  return ctx;
}
