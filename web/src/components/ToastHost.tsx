import React from 'react';
import { AlertTriangle, CheckCircle2, Info, X } from 'lucide-react';

export interface ToastItem {
  id: number;
  kind: 'success' | 'error' | 'info';
  message: string;
}

export const ToastHost: React.FC<{ toasts: ToastItem[]; onDismiss: (id: number) => void }> = ({
  toasts,
  onDismiss,
}) => {
  if (toasts.length === 0) return null;
  return (
    <div className="fixed bottom-4 right-4 z-[60] flex flex-col gap-2 max-w-sm pointer-events-none">
      {toasts.map((t) => {
        const color =
          t.kind === 'success' ? '#10b981' : t.kind === 'error' ? '#ef4444' : 'var(--velo-accent)';
        return (
          <div
            key={t.id}
            className="pointer-events-auto velo-card px-3.5 py-2.5 shadow-xl flex items-start gap-2.5 text-sm"
            style={{ borderLeft: `3px solid ${color}` }}
          >
            <span className="mt-0.5 shrink-0" style={{ color }}>
              {t.kind === 'success' ? (
                <CheckCircle2 className="h-4 w-4" />
              ) : t.kind === 'error' ? (
                <AlertTriangle className="h-4 w-4" />
              ) : (
                <Info className="h-4 w-4" />
              )}
            </span>
            <span className="flex-1 text-xs leading-relaxed">{t.message}</span>
            <button
              onClick={() => onDismiss(t.id)}
              className="opacity-50 hover:opacity-100 cursor-pointer"
            >
              <X className="h-3.5 w-3.5" />
            </button>
          </div>
        );
      })}
    </div>
  );
};
