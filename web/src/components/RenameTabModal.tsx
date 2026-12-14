import React, { useEffect, useRef, useState } from 'react';
import { Pencil, RotateCcw, X } from 'lucide-react';
import type { UiPreferences } from '../api/types';
import {
  DEFAULT_TAB_TITLE,
  formatDocumentTitle,
  MAX_TAB_TITLE_LEN,
  sanitizeTabTitle,
} from '../store/theme';

interface Props {
  open: boolean;
  tabTitle: string;
  showSpeedInTitle: boolean;
  speedUnit: UiPreferences['speedUnit'];
  speedBps: number;
  paused: boolean;
  queueLength: number;
  onClose: () => void;
  onSave: (tabTitle: string, showSpeedInTitle: boolean) => void;
}

export const RenameTabModal: React.FC<Props> = ({
  open,
  tabTitle,
  showSpeedInTitle,
  speedUnit,
  speedBps,
  paused,
  queueLength,
  onClose,
  onSave,
}) => {
  const [draft, setDraft] = useState(tabTitle);
  const [showSpeed, setShowSpeed] = useState(showSpeedInTitle);
  const inputRef = useRef<HTMLInputElement>(null);
  const prevOpenRef = useRef(false);
  const onCloseRef = useRef(onClose);
  onCloseRef.current = onClose;

  useEffect(() => {
    const justOpened = open && !prevOpenRef.current;
    prevOpenRef.current = open;
    if (!justOpened) return;
    setDraft(tabTitle);
    setShowSpeed(showSpeedInTitle);
    const id = window.setTimeout(() => {
      inputRef.current?.focus();
      inputRef.current?.select();
    }, 10);
    return () => window.clearTimeout(id);
  }, [open, tabTitle, showSpeedInTitle]);

  useEffect(() => {
    if (!open) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') onCloseRef.current();
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [open]);

  if (!open) return null;

  const cleanedDraft = sanitizeTabTitle(draft);
  const previewTitle = formatDocumentTitle({
    tabTitle: cleanedDraft,
    showSpeedInTitle: showSpeed,
    speedUnit,
    speedBps: speedBps > 0 ? speedBps : showSpeed && !paused && queueLength === 0 ? 84_200_000 : speedBps,
    paused,
    queueLength,
  });

  const handleSubmit = (e: React.FormEvent) => {
    e.preventDefault();
    onSave(cleanedDraft, showSpeed);
    onClose();
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center p-4"
      style={{ backgroundColor: 'rgba(2, 6, 15, 0.72)', backdropFilter: 'blur(5px)' }}
      onClick={onClose}
    >
      <form
        onSubmit={handleSubmit}
        onClick={(e) => e.stopPropagation()}
        className="velo-card w-full max-w-md p-5 space-y-4 shadow-2xl"
      >
        <div className="flex items-start justify-between gap-3">
          <div className="flex items-center gap-2.5">
            <div
              className="h-9 w-9 rounded-lg flex items-center justify-center shrink-0"
              style={{
                backgroundColor: 'color-mix(in srgb, var(--velo-accent) 14%, transparent)',
                color: 'var(--velo-accent)',
              }}
            >
              <Pencil className="h-4 w-4" />
            </div>
            <div>
              <h2 className="text-sm font-semibold">Rename Browser Tab</h2>
              <p className="text-[11px]" style={{ color: 'var(--velo-muted)' }}>
                Saved to this instance&apos;s config so multiple VeloNZB tabs stay distinct
              </p>
            </div>
          </div>
          <button
            type="button"
            onClick={onClose}
            aria-label="Close"
            className="velo-btn !p-1.5"
          >
            <X className="h-3.5 w-3.5" />
          </button>
        </div>

        <label className="flex flex-col gap-1.5 text-xs">
          <div className="flex items-center justify-between">
            <span style={{ color: 'var(--velo-muted)' }}>Tab / Instance Name</span>
            <span className="text-[10px] font-mono opacity-60">
              {draft.length}/{MAX_TAB_TITLE_LEN}
            </span>
          </div>
          <input
            ref={inputRef}
            type="text"
            maxLength={MAX_TAB_TITLE_LEN}
            placeholder={DEFAULT_TAB_TITLE}
            className="velo-input w-full"
            value={draft}
            onChange={(e) => setDraft(e.target.value)}
          />
        </label>

        {/* Browser tab preview */}
        <div className="space-y-1.5">
          <div className="text-[11px]" style={{ color: 'var(--velo-muted)' }}>
            Browser tab preview
          </div>
          <div
            className="rounded-t-lg border border-b-0 px-3 py-2 flex items-center gap-2 text-xs max-w-full"
            style={{
              backgroundColor: 'var(--velo-elevated)',
              borderColor: 'var(--velo-border)',
            }}
          >
            <img src="/icon-192.png" alt="" className="h-4 w-4 rounded-sm shrink-0" />
            <span className="truncate font-medium">{previewTitle}</span>
          </div>
        </div>

        <label className="flex items-center gap-2 text-xs cursor-pointer">
          <input
            type="checkbox"
            checked={showSpeed}
            onChange={(e) => setShowSpeed(e.target.checked)}
          />
          <span>Show live speed in browser tab title</span>
        </label>

        <div className="flex items-center justify-between gap-2 pt-2 border-t" style={{ borderColor: 'var(--velo-border)' }}>
          <div>
            {(cleanedDraft || tabTitle.trim()) && (
              <button
                type="button"
                onClick={() => setDraft('')}
                className="velo-btn !text-xs"
              >
                <RotateCcw className="h-3.5 w-3.5" /> Default ({DEFAULT_TAB_TITLE})
              </button>
            )}
          </div>
          <div className="flex items-center gap-2">
            <button type="button" onClick={onClose} className="velo-btn !text-xs">
              Cancel
            </button>
            <button type="submit" className="velo-btn velo-btn-primary !text-xs">
              Save
            </button>
          </div>
        </div>
      </form>
    </div>
  );
};
