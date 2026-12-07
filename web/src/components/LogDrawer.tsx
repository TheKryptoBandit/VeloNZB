import React, { useEffect, useMemo, useRef, useState } from 'react';
import { Copy, Terminal, X } from 'lucide-react';
import type { LogEntry } from '../api/types';

interface Props {
  open: boolean;
  logs: LogEntry[];
  onClose: () => void;
  onCopy: () => void;
}

export const LogDrawer: React.FC<Props> = ({ open, logs, onClose, onCopy }) => {
  const [level, setLevel] = useState<'ALL' | 'INFO' | 'WARN' | 'ERROR'>('ALL');
  const [search, setSearch] = useState('');
  const [autoScroll, setAutoScroll] = useState(true);
  const bodyRef = useRef<HTMLDivElement>(null);

  const filtered = useMemo(() => {
    const q = search.trim().toLowerCase();
    return logs.filter((l) => {
      if (level !== 'ALL' && l.level !== level) return false;
      if (q && !l.message.toLowerCase().includes(q) && !l.target.toLowerCase().includes(q)) {
        return false;
      }
      return true;
    });
  }, [logs, level, search]);

  useEffect(() => {
    if (open && autoScroll && bodyRef.current) {
      bodyRef.current.scrollTop = bodyRef.current.scrollHeight;
    }
  }, [open, autoScroll, filtered.length]);

  if (!open) return null;

  const badgeColor = (lvl: string) => {
    if (lvl === 'ERROR') return '#f87171';
    if (lvl === 'WARN') return '#fbbf24';
    return 'var(--velo-accent)';
  };

  return (
    <div
      className="fixed bottom-0 left-0 right-0 z-40 border-t shadow-2xl flex flex-col"
      style={{
        height: '38vh',
        minHeight: 240,
        backgroundColor: 'var(--velo-surface)',
        borderColor: 'var(--velo-border)',
      }}
    >
      <div
        className="flex flex-wrap items-center justify-between gap-2 px-4 py-2 border-b text-xs"
        style={{ borderColor: 'var(--velo-border)', backgroundColor: 'var(--velo-elevated)' }}
      >
        <div className="flex items-center gap-2 font-semibold">
          <Terminal className="h-4 w-4" style={{ color: 'var(--velo-accent)' }} />
          Live Engine Console
          <span className="font-normal opacity-60">({filtered.length} lines)</span>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          {(['ALL', 'INFO', 'WARN', 'ERROR'] as const).map((lvl) => (
            <button
              key={lvl}
              onClick={() => setLevel(lvl)}
              className="velo-btn !py-0.5 !px-2 !text-[11px]"
              style={
                level === lvl
                  ? { borderColor: 'var(--velo-accent)', color: 'var(--velo-accent)' }
                  : undefined
              }
            >
              {lvl}
            </button>
          ))}
          <input
            type="text"
            placeholder="Filter logs..."
            className="velo-input !py-0.5 !px-2 !text-xs w-40"
            value={search}
            onChange={(e) => setSearch(e.target.value)}
          />
          <label className="flex items-center gap-1 cursor-pointer select-none opacity-80">
            <input
              type="checkbox"
              checked={autoScroll}
              onChange={(e) => setAutoScroll(e.target.checked)}
            />
            Follow
          </label>
          <button
            onClick={() => {
              const text = filtered
                .map((l) => `${l.timestamp} [${l.level}] (${l.target}) ${l.message}`)
                .join('\n');
              navigator.clipboard?.writeText(text);
              onCopy();
            }}
            className="velo-btn !py-0.5 !px-2 !text-[11px]"
          >
            <Copy className="h-3 w-3" /> Copy
          </button>
          <button onClick={onClose} className="velo-btn !p-1">
            <X className="h-3.5 w-3.5" />
          </button>
        </div>
      </div>

      <div
        ref={bodyRef}
        className="flex-1 overflow-y-auto font-mono text-[12px] p-3 space-y-1"
        style={{ backgroundColor: 'var(--velo-bg)' }}
      >
        {filtered.length === 0 ? (
          <div className="opacity-50 py-6 text-center">No log events match current filter.</div>
        ) : (
          filtered.map((l) => (
            <div key={l.id} className="flex gap-2 leading-snug hover:bg-white/[0.02] px-1 rounded">
              <span className="shrink-0 opacity-45 tabular-nums">
                {new Date(l.timestamp).toLocaleTimeString()}
              </span>
              <span
                className="shrink-0 w-12 font-semibold"
                style={{ color: badgeColor(l.level) }}
              >
                {l.level}
              </span>
              <span className="shrink-0 opacity-60">[{l.target}]</span>
              <span className="break-all">{l.message}</span>
            </div>
          ))
        )}
      </div>
    </div>
  );
};
