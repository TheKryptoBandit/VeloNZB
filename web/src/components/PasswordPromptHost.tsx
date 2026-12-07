import React, { useState } from 'react';
import { Lock, Play, X } from 'lucide-react';
import { api } from '../api/client';

export interface PasswordPromptItem {
  job_id: string;
  nzo_id: string;
  job_name: string;
  filename: string;
  format: string;
}

interface Props {
  items: PasswordPromptItem[];
  onDismiss: (jobId: string) => void;
  onSubmitted: (jobName: string) => void;
  onError: (msg: string) => void;
}

export const PasswordPromptHost: React.FC<Props> = ({
  items,
  onDismiss,
  onSubmitted,
  onError,
}) => {
  const [values, setValues] = useState<Record<string, string>>({});
  const [busyId, setBusyId] = useState<string | null>(null);

  if (items.length === 0) return null;

  const submit = async (item: PasswordPromptItem) => {
    const pw = (values[item.job_id] || '').trim();
    if (!pw) {
      onError('Enter an archive password first');
      return;
    }
    setBusyId(item.job_id);
    try {
      await api.patchJob(item.job_id, { password: pw });
      await api.resumeJob(item.job_id).catch(() => {});
      onSubmitted(item.job_name);
      onDismiss(item.job_id);
    } catch (e) {
      onError(e instanceof Error ? e.message : 'Failed saving archive password');
    } finally {
      setBusyId(null);
    }
  };

  return (
    <div className="fixed top-16 right-4 z-[65] flex flex-col gap-2.5 max-w-sm w-[calc(100vw-2rem)]">
      {items.map((it) => (
        <div
          key={it.job_id}
          className="velo-card p-3.5 shadow-2xl space-y-2.5 text-xs"
          style={{ borderLeft: '3px solid #f59e0b' }}
        >
          <div className="flex items-start justify-between gap-2">
            <div className="flex items-center gap-2 font-semibold text-amber-400">
              <Lock className="h-4 w-4 shrink-0" />
              <span>Encrypted {it.format} Detected</span>
            </div>
            <button
              onClick={() => onDismiss(it.job_id)}
              className="opacity-55 hover:opacity-100 cursor-pointer"
              title="Dismiss"
            >
              <X className="h-3.5 w-3.5" />
            </button>
          </div>
          <div className="space-y-0.5">
            <div className="font-medium truncate">{it.job_name}</div>
            <div className="font-mono text-[10px] truncate opacity-65">{it.filename}</div>
          </div>
          <form
            onSubmit={(e) => {
              e.preventDefault();
              submit(it);
            }}
            className="flex gap-1.5"
          >
            <input
              type="text"
              placeholder="Enter archive password..."
              className="velo-input !py-1.5 flex-1 !text-xs font-mono"
              value={values[it.job_id] || ''}
              onChange={(e) => setValues((v) => ({ ...v, [it.job_id]: e.target.value }))}
            />
            <button
              type="submit"
              disabled={busyId === it.job_id}
              className="velo-btn velo-btn-primary !py-1.5 !px-2.5 !text-xs shrink-0"
            >
              <Play className="h-3 w-3" /> Apply
            </button>
          </form>
        </div>
      ))}
    </div>
  );
};
