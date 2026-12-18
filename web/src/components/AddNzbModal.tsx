import React, { useEffect, useRef, useState } from 'react';
import {
  AlertTriangle,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Eye,
  FileUp,
  Link2,
  Lock,
  ShieldCheck,
  Upload,
  X,
  Zap,
} from 'lucide-react';
import { api } from '../api/client';
import type { CategoryConfig, NzbInspectResult } from '../api/types';
import { formatBytes } from '../utils/format';

interface Props {
  open: boolean;
  initialFiles?: File[];
  targetInstanceName?: string | null;
  categories: CategoryConfig[];
  scripts: string[];
  onClose: () => void;
  onSuccess: (message: string) => void;
  onError: (message: string) => void;
}

export const AddNzbModal: React.FC<Props> = ({
  open,
  initialFiles,
  targetInstanceName,
  categories,
  scripts,
  onClose,
  onSuccess,
  onError,
}) => {
  const [tab, setTab] = useState<'file' | 'url'>('file');
  const [files, setFiles] = useState<File[]>([]);
  const [url, setUrl] = useState('');
  const [name, setName] = useState('');
  const [category, setCategory] = useState('default');
  const [priority, setPriority] = useState(0);
  const [ppOption, setPpOption] = useState(3);
  const [script, setScript] = useState('');
  const [password, setPassword] = useState('');
  const [tags, setTags] = useState('');
  const [directUnpack, setDirectUnpack] = useState(true);
  const [paused, setPaused] = useState(false);
  const [busy, setBusy] = useState(false);
  const [inspectBusy, setInspectBusy] = useState(false);
  const [inspected, setInspected] = useState<NzbInspectResult[]>([]);
  const [showFilesFor, setShowFilesFor] = useState<string | null>(null);
  const [dragOver, setDragOver] = useState(false);
  const fileRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (open && initialFiles && initialFiles.length > 0) {
      setFiles(initialFiles);
      setInspected([]);
      setTab('file');
    }
  }, [open, initialFiles]);

  if (!open) return null;

  const runInspect = async () => {
    setInspectBusy(true);
    setInspected([]);
    try {
      if (tab === 'file') {
        if (files.length === 0) {
          onError('Select at least one .nzb or .nzb.gz file to inspect');
          return;
        }
        const form = new FormData();
        files.forEach((f) => form.append('file', f, f.name));
        if (name.trim()) form.append('name', name.trim());
        form.append('category', category);
        if (password) form.append('password', password);
        const res = await api.inspectNzbs(form);
        if (res.errors?.length) {
          onError(res.errors.map((x) => `${x.file}: ${x.error}`).join('; '));
        }
        setInspected(res.items || []);
      } else {
        if (!url.trim()) {
          onError('Enter an NZB URL to inspect');
          return;
        }
        const res = await api.inspectNzbUrl({
          url: url.trim(),
          name: name.trim() || null,
          category,
          password: password || null,
          source: 'manual_url',
        });
        setInspected([res]);
      }
    } catch (err) {
      onError(err instanceof Error ? err.message : 'Inspect failed');
    } finally {
      setInspectBusy(false);
    }
  };

  const submit = async (e: React.FormEvent) => {
    e.preventDefault();
    setBusy(true);
    try {
      if (tab === 'file') {
        if (files.length === 0) {
          onError('Select at least one .nzb or .nzb.gz file');
          setBusy(false);
          return;
        }
        const form = new FormData();
        files.forEach((f) => form.append('file', f, f.name));
        if (name.trim()) form.append('name', name.trim());
        form.append('category', category);
        form.append('priority', String(priority));
        form.append('pp_option', String(ppOption));
        if (script) form.append('script', script);
        if (password) form.append('password', password);
        if (tags.trim()) form.append('tags', tags.trim());
        form.append('direct_unpack', String(directUnpack));
        form.append('paused', String(paused));

        const res = await api.uploadNzbs(form);
        if (res.errors?.length) {
          onError(res.errors.map((x) => `${x.file}: ${x.error}`).join('; '));
        }
        if (res.added?.length) {
          onSuccess(`Queued ${res.added.length} download(s)`);
          setFiles([]);
          setName('');
          setPassword('');
          onClose();
        }
      } else {
        if (!url.trim()) {
          onError('Enter an NZB URL');
          setBusy(false);
          return;
        }
        const job = await api.addNzbUrl({
          url: url.trim(),
          name: name.trim() || null,
          category,
          priority,
          pp_option: ppOption,
          script: script || null,
          password: password || null,
          tags: tags
            .split(',')
            .map((t) => t.trim())
            .filter(Boolean),
          direct_unpack: directUnpack,
          paused,
          source: 'manual_url',
        });
        onSuccess(`Queued "${job.name}"`);
        setUrl('');
        setName('');
        setPassword('');
        onClose();
      }
    } catch (err) {
      onError(err instanceof Error ? err.message : 'Failed adding NZB');
    } finally {
      setBusy(false);
    }
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center p-4"
      style={{ backgroundColor: 'rgba(2, 6, 15, 0.72)', backdropFilter: 'blur(6px)' }}
      onClick={onClose}
    >
      <form
        onSubmit={submit}
        onClick={(e) => e.stopPropagation()}
        className="velo-card w-full max-w-2xl p-5 shadow-2xl flex flex-col gap-4 max-h-[92vh] overflow-y-auto"
      >
        <div className="flex items-center justify-between">
          <div>
            <div className="flex items-center gap-2">
              <h2 className="text-lg font-semibold">Add NZB Download</h2>
              {targetInstanceName && (
                <span
                  className="velo-badge !text-[11px]"
                  style={{
                    backgroundColor: 'color-mix(in srgb, var(--velo-accent) 16%, transparent)',
                    color: 'var(--velo-accent)',
                  }}
                >
                  Target: {targetInstanceName}
                </span>
              )}
            </div>
            <p className="text-xs" style={{ color: 'var(--velo-muted)' }}>
              Supports .nzb, gzipped .nzb.gz, inline {'{{password}}'}, and custom rules
            </p>
          </div>
          <button type="button" onClick={onClose} className="velo-btn !p-1.5">
            <X className="h-4 w-4" />
          </button>
        </div>

        <div className="grid grid-cols-2 gap-2">
          <button
            type="button"
            onClick={() => setTab('file')}
            className={`velo-btn ${tab === 'file' ? 'velo-btn-primary' : ''}`}
          >
            <FileUp className="h-4 w-4" /> Upload Files
          </button>
          <button
            type="button"
            onClick={() => setTab('url')}
            className={`velo-btn ${tab === 'url' ? 'velo-btn-primary' : ''}`}
          >
            <Link2 className="h-4 w-4" /> Fetch from URL
          </button>
        </div>

        {tab === 'file' ? (
          <div
            onDragOver={(e) => {
              e.preventDefault();
              setDragOver(true);
            }}
            onDragLeave={() => setDragOver(false)}
            onDrop={(e) => {
              e.preventDefault();
              setDragOver(false);
              const dropped = Array.from(e.dataTransfer.files);
              if (dropped.length) setFiles((prev) => [...prev, ...dropped]);
            }}
            onClick={() => fileRef.current?.click()}
            className="cursor-pointer rounded-xl border-2 border-dashed p-6 text-center transition-colors"
            style={{
              borderColor: dragOver ? 'var(--velo-accent)' : 'var(--velo-border)',
              backgroundColor: 'var(--velo-bg)',
            }}
          >
            <Upload
              className="mx-auto mb-2 h-7 w-7"
              style={{ color: dragOver ? 'var(--velo-accent)' : 'var(--velo-muted)' }}
            />
            <div className="text-sm font-medium">
              Drop `.nzb` or `.nzb.gz` files here, or click to browse
            </div>
            <input
              ref={fileRef}
              type="file"
              accept=".nzb,.gz"
              multiple
              className="hidden"
              onChange={(e) => {
                const picked = Array.from(e.target.files || []);
                if (picked.length) setFiles((prev) => [...prev, ...picked]);
              }}
            />
            {files.length > 0 && (
              <div className="mt-3 flex flex-wrap justify-center gap-1.5">
                {files.map((f, i) => (
                  <span
                    key={`${f.name}-${i}`}
                    className="velo-badge"
                    style={{
                      backgroundColor: 'var(--velo-elevated)',
                      border: '1px solid var(--velo-border)',
                    }}
                  >
                    {f.name}
                    <button
                      type="button"
                      onClick={(e) => {
                        e.stopPropagation();
                        setFiles((prev) => prev.filter((_, idx) => idx !== i));
                      }}
                      className="ml-1 opacity-70 hover:opacity-100"
                    >
                      ×
                    </button>
                  </span>
                ))}
              </div>
            )}
          </div>
        ) : (
          <label className="flex flex-col gap-1 text-xs">
            <span style={{ color: 'var(--velo-muted)' }}>NZB Download URL</span>
            <input
              type="url"
              required
              placeholder="https://indexer.example/getnzb/..."
              className="velo-input w-full"
              value={url}
              onChange={(e) => setUrl(e.target.value)}
            />
          </label>
        )}

        <div className="grid grid-cols-1 sm:grid-cols-2 gap-3 text-xs">
          <label className="flex flex-col gap-1">
            <span style={{ color: 'var(--velo-muted)' }}>Custom Name (optional)</span>
            <input
              type="text"
              placeholder="Auto from NZB"
              className="velo-input"
              value={name}
              onChange={(e) => setName(e.target.value)}
            />
          </label>
          <label className="flex flex-col gap-1">
            <span style={{ color: 'var(--velo-muted)' }}>Category</span>
            <select
              className="velo-input"
              value={category}
              onChange={(e) => setCategory(e.target.value)}
            >
              {categories.map((c) => (
                <option key={c.name} value={c.name}>
                  {c.name}
                </option>
              ))}
            </select>
          </label>
          <label className="flex flex-col gap-1">
            <span style={{ color: 'var(--velo-muted)' }}>Priority</span>
            <select
              className="velo-input"
              value={priority}
              onChange={(e) => setPriority(Number(e.target.value))}
            >
              <option value={2}>Force</option>
              <option value={1}>High</option>
              <option value={0}>Normal</option>
              <option value={-1}>Low</option>
              <option value={-2}>Paused</option>
            </select>
          </label>
          <label className="flex flex-col gap-1">
            <span style={{ color: 'var(--velo-muted)' }}>Post-Processing</span>
            <select
              className="velo-input"
              value={ppOption}
              onChange={(e) => setPpOption(Number(e.target.value))}
            >
              <option value={3}>+Repair, Unpack & Delete Archives</option>
              <option value={2}>+Repair & Unpack (keep archives)</option>
              <option value={1}>+Repair only</option>
              <option value={0}>Download only</option>
            </select>
          </label>
          <label className="flex flex-col gap-1">
            <span style={{ color: 'var(--velo-muted)' }}>Archive Password (optional)</span>
            <input
              type="text"
              placeholder="Secret password"
              className="velo-input"
              value={password}
              onChange={(e) => setPassword(e.target.value)}
            />
          </label>
          <label className="flex flex-col gap-1">
            <span style={{ color: 'var(--velo-muted)' }}>Post-Proc Script</span>
            <select
              className="velo-input"
              value={script}
              onChange={(e) => setScript(e.target.value)}
            >
              <option value="">Category Default / None</option>
              {scripts.map((s) => (
                <option key={s} value={s}>
                  {s}
                </option>
              ))}
            </select>
          </label>
        </div>

        <label className="flex flex-col gap-1 text-xs">
          <span style={{ color: 'var(--velo-muted)' }}>Tags (comma-separated)</span>
          <input
            type="text"
            placeholder="4k, remux, priority"
            className="velo-input"
            value={tags}
            onChange={(e) => setTags(e.target.value)}
          />
        </label>

        <div className="flex flex-wrap items-center gap-5 text-xs pt-1">
          <label className="flex items-center gap-2 cursor-pointer">
            <input
              type="checkbox"
              checked={directUnpack}
              onChange={(e) => setDirectUnpack(e.target.checked)}
              className="accent-cyan-400"
            />
            <Zap className="h-3.5 w-3.5" style={{ color: 'var(--velo-accent)' }} />
            <span>Enable Direct-Unpack</span>
          </label>
          <label className="flex items-center gap-2 cursor-pointer">
            <input
              type="checkbox"
              checked={paused}
              onChange={(e) => setPaused(e.target.checked)}
              className="accent-cyan-400"
            />
            <span>Add paused</span>
          </label>
        </div>

        {inspected.length > 0 && (
          <div className="space-y-2.5 text-xs">
            <div className="font-semibold flex items-center gap-1.5" style={{ color: 'var(--velo-accent)' }}>
              <Eye className="h-3.5 w-3.5" /> NZB Pre-Queue Inspection ({inspected.length})
            </div>
            {inspected.map((it) => {
              const key = `${it.nzb_filename}-${it.total_bytes}`;
              const openFiles = showFilesFor === key;
              return (
                <div key={key} className="velo-elevated p-3 space-y-2">
                  <div className="flex flex-wrap items-start justify-between gap-2">
                    <div className="min-w-0">
                      <div className="font-semibold text-sm flex items-center gap-1.5 truncate">
                        <span className="truncate">{it.name}</span>
                        {it.detected_password && <Lock className="h-3.5 w-3.5 text-amber-400 shrink-0" />}
                      </div>
                      <div className="text-[11px] tabular-nums" style={{ color: 'var(--velo-muted)' }}>
                        {formatBytes(it.total_bytes)} total · {formatBytes(it.data_bytes)} data ·{' '}
                        {it.par2_overhead_percent.toFixed(1)}% PAR2
                        {it.par2_held_bytes > 0 && (
                          <span className="text-emerald-400">
                            {' '}
                            ({formatBytes(it.par2_held_bytes)} held)
                          </span>
                        )}{' '}
                        · {it.total_files} files · {it.total_segments} segs · Age {it.avg_age_days}d
                      </div>
                    </div>
                    <span className="velo-badge" style={{ backgroundColor: 'var(--velo-bg)' }}>
                      {it.effective_category}
                    </span>
                  </div>

                  {it.rejected && (
                    <div className="flex items-center gap-1.5 text-rose-400 bg-rose-500/10 border border-rose-500/25 rounded-lg px-2.5 py-1.5">
                      <AlertTriangle className="h-3.5 w-3.5 shrink-0" />
                      <span>
                        Would be <strong>REJECTED</strong> by rule <code>{it.rejected[0]}</code>: {it.rejected[1]}
                      </span>
                    </div>
                  )}

                  {it.is_duplicate && (
                    <div className="flex items-center gap-1.5 text-amber-300 bg-amber-500/10 border border-amber-500/25 rounded-lg px-2.5 py-1.5">
                      <AlertTriangle className="h-3.5 w-3.5 shrink-0" />
                      <span>Matches an existing queued or completed download (duplicate).</span>
                    </div>
                  )}

                  {it.matched_rules.length > 0 && !it.rejected && (
                    <div className="flex flex-wrap items-center gap-1.5 text-[11px]">
                      <ShieldCheck className="h-3.5 w-3.5 text-emerald-400" />
                      <span className="opacity-75">Rules:</span>
                      {it.matched_rules.map((r) => (
                        <span key={r} className="velo-badge" style={{ backgroundColor: 'rgba(16,185,129,0.16)', color: '#34d399' }}>
                          {r}
                        </span>
                      ))}
                      {it.rule_tags.map((t) => (
                        <span key={t} className="velo-badge" style={{ backgroundColor: 'var(--velo-bg)', color: 'var(--velo-accent)' }}>
                          #{t}
                        </span>
                      ))}
                      {it.rule_paused && <span className="text-amber-400">(will pause)</span>}
                    </div>
                  )}

                  {it.sorter_preview_path && (
                    <div className="text-[11px] font-mono opacity-80 truncate">
                      Sorted output → <span style={{ color: 'var(--velo-accent)' }}>{it.sorter_preview_path}</span>
                    </div>
                  )}

                  {it.retention_matches.length > 0 && (
                    <div className="flex flex-wrap gap-1.5 text-[11px]">
                      {it.retention_matches.map((rm) => (
                        <span
                          key={rm.server_id}
                          className="velo-badge"
                          style={{
                            backgroundColor: rm.covered ? 'rgba(16,185,129,0.14)' : 'rgba(239,68,68,0.16)',
                            color: rm.covered ? '#34d399' : '#f87171',
                          }}
                        >
                          {rm.covered ? <CheckCircle2 className="h-3 w-3" /> : <AlertTriangle className="h-3 w-3" />}
                          {rm.server_name}
                          {rm.retention_days === 0
                            ? ' (∞)'
                            : rm.covered
                              ? ` (+${rm.margin_days}d)`
                              : ` (${rm.margin_days}d expired)`}
                        </span>
                      ))}
                    </div>
                  )}

                  <button
                    type="button"
                    onClick={() => setShowFilesFor(openFiles ? null : key)}
                    className="flex items-center gap-1 text-[11px] opacity-80 hover:opacity-100 cursor-pointer"
                  >
                    {openFiles ? <ChevronDown className="h-3.5 w-3.5" /> : <ChevronRight className="h-3.5 w-3.5" />}
                    {openFiles ? 'Hide' : 'Show'} file tree ({it.files.length})
                  </button>

                  {openFiles && (
                    <div
                      className="max-h-36 overflow-y-auto rounded border p-2 font-mono text-[10px] space-y-1"
                      style={{ backgroundColor: 'var(--velo-bg)', borderColor: 'var(--velo-border)' }}
                    >
                      {it.files.map((f, i) => (
                        <div key={i} className="flex items-center justify-between gap-2">
                          <span className="truncate">{f.filename}</span>
                          <span className="shrink-0 tabular-nums opacity-75">
                            {formatBytes(f.total_bytes)} · {f.segments}s
                            {f.would_hold && <span className="text-cyan-400 ml-1">[HELD]</span>}
                          </span>
                        </div>
                      ))}
                    </div>
                  )}
                </div>
              );
            })}
          </div>
        )}

        <div className="flex justify-between items-center gap-2 pt-2 border-t" style={{ borderColor: 'var(--velo-border)' }}>
          <button
            type="button"
            disabled={inspectBusy || (tab === 'file' ? files.length === 0 : !url.trim())}
            onClick={runInspect}
            className="velo-btn"
          >
            <Eye className="h-3.5 w-3.5" /> {inspectBusy ? 'Inspecting...' : 'Inspect Preview'}
          </button>
          <div className="flex gap-2">
            <button type="button" onClick={onClose} className="velo-btn">
              Cancel
            </button>
            <button type="submit" disabled={busy} className="velo-btn velo-btn-primary">
              {busy ? 'Queueing...' : 'Enqueue Download'}
            </button>
          </div>
        </div>
      </form>
    </div>
  );
};
