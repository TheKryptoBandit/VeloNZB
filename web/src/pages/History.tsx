import React, { useEffect, useMemo, useState } from 'react';
import {
  CheckCircle2,
  ChevronDown,
  ChevronLeft,
  ChevronRight,
  FolderOpen,
  RotateCcw,
  Search,
  Trash2,
  XCircle,
  Zap,
} from 'lucide-react';
import { api } from '../api/client';
import type { CategoryConfig, HistoryRecord, ServerRuntimeStats, UiPreferences } from '../api/types';
import { formatBytes, formatDuration, formatRelativeTime, formatSpeed } from '../utils/format';

const PAGE_SIZE = 50;

interface Props {
  categories: CategoryConfig[];
  servers: ServerRuntimeStats[];
  speedUnit: UiPreferences['speedUnit'];
  refreshSignal: number;
  onToast: (kind: 'success' | 'error' | 'info', msg: string) => void;
}

export const History: React.FC<Props> = ({
  categories,
  servers,
  speedUnit,
  refreshSignal,
  onToast,
}) => {
  const [items, setItems] = useState<HistoryRecord[]>([]);
  const [total, setTotal] = useState(0);
  const [page, setPage] = useState(0);
  const [search, setSearch] = useState('');
  const [appliedSearch, setAppliedSearch] = useState('');
  const [cat, setCat] = useState('');
  const [failedOnly, setFailedOnly] = useState(false);
  const [hideArchived, setHideArchived] = useState(false);
  const [expanded, setExpanded] = useState<string | null>(null);
  const [retryPw, setRetryPw] = useState('');

  const serverNameMap = useMemo(() => {
    const map = new Map<string, string>();
    for (const s of servers) {
      map.set(s.id, s.name || s.host || s.id);
    }
    return map;
  }, [servers]);

  const load = async (targetPage = page, targetSearch = appliedSearch) => {
    try {
      const res = await api.getHistory({
        start: targetPage * PAGE_SIZE,
        limit: PAGE_SIZE,
        category: cat || undefined,
        search: targetSearch || undefined,
        failed_only: failedOnly,
        include_archived: !hideArchived,
      });
      if (res.total > 0 && targetPage * PAGE_SIZE >= res.total) {
        setPage(Math.max(0, Math.ceil(res.total / PAGE_SIZE) - 1));
        return;
      }
      setItems(res.items);
      setTotal(res.total);
    } catch (e) {
      onToast('error', e instanceof Error ? e.message : 'Failed loading history');
    }
  };

  useEffect(() => {
    load(page, appliedSearch);
  }, [cat, failedOnly, hideArchived, appliedSearch, page, refreshSignal]);

  const totalPages = Math.max(1, Math.ceil(total / PAGE_SIZE));
  const pageStart = total === 0 ? 0 : page * PAGE_SIZE + 1;
  const pageEnd = Math.min(total, page * PAGE_SIZE + items.length);

  const purge = async (onlyFailed: boolean) => {
    if (!confirm(onlyFailed ? 'Purge all failed history items?' : 'Purge ALL history entries?')) {
      return;
    }
    const res = await api.purgeHistory(onlyFailed);
    onToast('info', `Removed ${res.removed} history item(s)`);
    load();
  };

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h1 className="text-xl font-bold tracking-tight">Download History ({total})</h1>
          <p className="text-xs" style={{ color: 'var(--velo-muted)' }}>
            Inspect stage timing waterfalls, PAR2 block stats, server distribution, and script output
          </p>
        </div>
        <div className="flex items-center gap-2">
          <button
            onClick={async () => {
              const r = await api.retryAllHistory();
              onToast('info', `Re-queued ${r.retried} failed job(s)`);
              load();
            }}
            className="velo-btn !text-xs"
          >
            <RotateCcw className="h-3.5 w-3.5" /> Retry All Failed
          </button>
          <button onClick={() => purge(true)} className="velo-btn !text-xs">
            Purge Failed
          </button>
          <button onClick={() => purge(false)} className="velo-btn velo-btn-danger !text-xs">
            <Trash2 className="h-3.5 w-3.5" /> Purge All
          </button>
        </div>
      </div>

      <div className="velo-card p-3 flex flex-wrap items-center gap-3">
        <form
          onSubmit={(e) => {
            e.preventDefault();
            const q = search.trim();
            setPage(0);
            if (q === appliedSearch) {
              load(0, q);
            } else {
              setAppliedSearch(q);
            }
          }}
          className="relative"
        >
          <Search
            className="h-3.5 w-3.5 absolute left-2.5 top-1/2 -translate-y-1/2"
            style={{ color: 'var(--velo-muted)' }}
          />
          <input
            type="text"
            placeholder="Search history..."
            className="velo-input !pl-8 !py-1.5 w-60"
            value={search}
            onChange={(e) => {
              const val = e.target.value;
              setSearch(val);
              if (val === '' && appliedSearch !== '') {
                setPage(0);
                setAppliedSearch('');
              }
            }}
          />
        </form>
        <select
          className="velo-input !py-1.5 text-xs"
          value={cat}
          onChange={(e) => {
            setPage(0);
            setCat(e.target.value);
          }}
        >
          <option value="">All Categories</option>
          {categories.map((c) => (
            <option key={c.name} value={c.name}>
              {c.name}
            </option>
          ))}
        </select>
        <label className="flex items-center gap-1.5 text-xs cursor-pointer">
          <input
            type="checkbox"
            checked={failedOnly}
            onChange={(e) => {
              setPage(0);
              setFailedOnly(e.target.checked);
            }}
          />
          Failed only
        </label>
        <label className="flex items-center gap-1.5 text-xs cursor-pointer">
          <input
            type="checkbox"
            checked={hideArchived}
            onChange={(e) => {
              setPage(0);
              setHideArchived(e.target.checked);
            }}
          />
          Hide *arr archived
        </label>
      </div>

      {items.length === 0 ? (
        <div className="velo-card py-16 text-center text-sm" style={{ color: 'var(--velo-muted)' }}>
          No history records found.
        </div>
      ) : (
        <div className="space-y-2">
          {items.map((h) => {
            const isExp = expanded === h.id;
            const totalTime = Math.max(
              0.01,
              h.download_secs + h.verify_secs + h.repair_secs + h.unpack_secs + h.script_secs,
            );
            const srvTotal = Object.values(h.server_bytes).reduce((a, b) => a + b, 0);

            return (
              <div key={h.id} className="velo-card overflow-hidden">
                <div
                  className="px-4 flex items-center gap-3 cursor-pointer"
                  style={{ paddingTop: 'var(--velo-row-py)', paddingBottom: 'var(--velo-row-py)' }}
                  onClick={() => setExpanded(isExp ? null : h.id)}
                >
                  {isExp ? (
                    <ChevronDown className="h-4 w-4 shrink-0 opacity-60" />
                  ) : (
                    <ChevronRight className="h-4 w-4 shrink-0 opacity-60" />
                  )}
                  {h.status === 'completed' ? (
                    <CheckCircle2 className="h-4 w-4 text-emerald-400 shrink-0" />
                  ) : (
                    <XCircle className="h-4 w-4 text-rose-400 shrink-0" />
                  )}
                  <div className="flex-1 min-w-0">
                    <div className="font-semibold text-sm truncate">{h.name}</div>
                    <div
                      className="flex flex-wrap items-center gap-2 text-[11px] mt-0.5"
                      style={{ color: 'var(--velo-muted)' }}
                    >
                      <span className="velo-badge !text-[10px]" style={{ backgroundColor: 'var(--velo-elevated)' }}>
                        {h.category}
                      </span>
                      {h.archived && (
                        <span
                          className="velo-badge !text-[10px] opacity-80"
                          style={{ backgroundColor: 'var(--velo-elevated)' }}
                          title="Removed from SABnzbd API by Sonarr/Radarr; preserved in VeloNZB history"
                        >
                          *arr archived
                        </span>
                      )}
                      <span className="tabular-nums">{formatBytes(h.total_bytes)}</span>
                      <span className="tabular-nums">
                        avg {formatSpeed(h.avg_speed_bps, speedUnit)}
                      </span>
                      <span className="tabular-nums">{formatDuration(totalTime)}</span>
                      <span>{formatRelativeTime(h.completed_at)}</span>
                      {h.direct_unpacked && (
                        <span className="inline-flex items-center gap-0.5 text-cyan-400">
                          <Zap className="h-3 w-3" /> Direct-Unpacked
                        </span>
                      )}
                      {h.par2_repaired && (
                        <span className="text-amber-400">
                          Repaired {h.par2_blocks_repaired} blk
                        </span>
                      )}
                      {h.error_message && (
                        <span className="text-rose-400 truncate max-w-md">{h.error_message}</span>
                      )}
                    </div>
                  </div>
                  <div
                    className="flex items-center gap-1 shrink-0"
                    onClick={(e) => e.stopPropagation()}
                  >
                    {h.status === 'failed' && (
                      <button
                        onClick={async () => {
                          await api.markHistoryCompleted(h.id);
                          onToast('info', `Marked "${h.name}" as completed`);
                          load();
                        }}
                        className="velo-btn !p-1.5"
                        title="Mark as completed"
                      >
                        <CheckCircle2 className="h-3.5 w-3.5 text-emerald-400" />
                      </button>
                    )}
                    {h.nzb_backup_path && (
                      <button
                        onClick={async () => {
                          try {
                            await api.retryHistory(h.id);
                            onToast('success', `Re-queued "${h.name}"`);
                            load();
                          } catch (err) {
                            onToast('error', err instanceof Error ? err.message : 'Retry failed');
                          }
                        }}
                        className="velo-btn !p-1.5"
                        title="Retry download"
                      >
                        <RotateCcw className="h-3.5 w-3.5" />
                      </button>
                    )}
                    <button
                      onClick={async () => {
                        await api.deleteHistory(h.id, false);
                        onToast('info', 'Removed history record');
                        load();
                      }}
                      className="velo-btn velo-btn-danger !p-1.5"
                      title="Delete history entry"
                    >
                      <Trash2 className="h-3.5 w-3.5" />
                    </button>
                  </div>
                </div>

                {isExp && (
                  <div
                    className="border-t px-5 py-4 space-y-4 text-xs"
                    style={{ borderColor: 'var(--velo-border)', backgroundColor: 'var(--velo-bg)' }}
                  >
                    {h.final_path && (
                      <div className="flex items-center gap-2 font-mono text-[11px] opacity-85">
                        <FolderOpen className="h-3.5 w-3.5 shrink-0" style={{ color: 'var(--velo-accent)' }} />
                        <span className="break-all">{h.final_path}</span>
                      </div>
                    )}

                    {/* Timing waterfall */}
                    <div className="space-y-1.5">
                      <div className="font-semibold">Stage Timing Waterfall</div>
                      <div className="h-3 rounded-full overflow-hidden flex" style={{ backgroundColor: 'var(--velo-elevated)' }}>
                        {[
                          ['Download', h.download_secs, '#22d3ee'],
                          ['Verify', h.verify_secs, '#818cf8'],
                          ['Repair', h.repair_secs, '#f59e0b'],
                          ['Unpack', h.unpack_secs, '#a78bfa'],
                          ['Script', h.script_secs, '#10b981'],
                        ].map(([lbl, sec, col]) => {
                          const pct = ((sec as number) / totalTime) * 100;
                          if (pct <= 0.2) return null;
                          return (
                            <div
                              key={lbl as string}
                              title={`${lbl}: ${(sec as number).toFixed(2)}s`}
                              style={{ width: `${pct}%`, backgroundColor: col as string }}
                            />
                          );
                        })}
                      </div>
                      <div className="flex flex-wrap gap-4 text-[11px] tabular-nums" style={{ color: 'var(--velo-muted)' }}>
                        <span>Download: {h.download_secs.toFixed(1)}s</span>
                        <span>Verify: {h.verify_secs.toFixed(2)}s</span>
                        <span>Repair: {h.repair_secs.toFixed(2)}s</span>
                        <span>Unpack: {h.unpack_secs.toFixed(2)}s</span>
                        <span>Script: {h.script_secs.toFixed(2)}s</span>
                      </div>
                    </div>

                    {srvTotal > 0 && (
                      <div className="space-y-1">
                        <div className="font-semibold">Server Share</div>
                        <div className="flex flex-wrap gap-2">
                          {Object.entries(h.server_bytes).map(([sid, b]) => {
                            const label = serverNameMap.get(sid) ?? sid;
                            return (
                              <span
                                key={sid}
                                className="velo-elevated px-2.5 py-1 tabular-nums"
                                title={label !== sid ? `Server ID: ${sid}` : undefined}
                              >
                                {label}: {formatBytes(b)} ({((b / srvTotal) * 100).toFixed(0)}%)
                              </span>
                            );
                          })}
                        </div>
                      </div>
                    )}

                    {h.stage_log.length > 0 && (
                      <div className="space-y-1">
                        <div className="font-semibold">Pipeline Log</div>
                        <div className="space-y-1 font-mono text-[11px]">
                          {h.stage_log.map((s, i) => (
                            <div key={i} className="flex gap-2 opacity-85">
                              <span style={{ color: 'var(--velo-accent)' }}>[{s.stage}]</span>
                              <span>{s.message}</span>
                            </div>
                          ))}
                        </div>
                      </div>
                    )}

                    {h.script_log && (
                      <div className="space-y-1">
                        <div className="font-semibold">
                          Script Output ({h.script}, exit {h.script_exit_code ?? '?'})
                        </div>
                        <pre className="velo-elevated p-3 overflow-x-auto font-mono text-[11px] max-h-48">
                          {h.script_log}
                        </pre>
                      </div>
                    )}

                    {h.status === 'failed' && h.nzb_backup_path && (
                      <div className="flex items-center gap-2 pt-1">
                        <input
                          type="text"
                          placeholder="Retry with different archive password..."
                          className="velo-input !py-1 w-72 !text-xs"
                          value={retryPw}
                          onChange={(e) => setRetryPw(e.target.value)}
                        />
                        <button
                          onClick={async () => {
                            try {
                              await api.retryHistory(h.id, retryPw);
                              setRetryPw('');
                              onToast('success', `Retrying "${h.name}"`);
                              load();
                            } catch (err) {
                              onToast('error', err instanceof Error ? err.message : 'Retry failed');
                            }
                          }}
                          className="velo-btn velo-btn-primary !py-1 !text-xs"
                        >
                          <RotateCcw className="h-3.5 w-3.5" /> Retry with Password
                        </button>
                      </div>
                    )}
                  </div>
                )}
              </div>
            );
          })}

          {total > PAGE_SIZE && (
            <div className="velo-card px-4 py-2.5 flex flex-wrap items-center justify-between gap-2 text-xs">
              <span className="tabular-nums" style={{ color: 'var(--velo-muted)' }}>
                Showing {pageStart}–{pageEnd} of {total}
              </span>
              <div className="flex items-center gap-2">
                <button
                  type="button"
                  disabled={page === 0}
                  onClick={() => setPage((p) => Math.max(0, p - 1))}
                  className="velo-btn !py-1 !px-2.5 !text-xs disabled:opacity-40"
                >
                  <ChevronLeft className="h-3.5 w-3.5" /> Previous
                </button>
                <span className="tabular-nums px-1" style={{ color: 'var(--velo-muted)' }}>
                  Page {page + 1} / {totalPages}
                </span>
                <button
                  type="button"
                  disabled={page + 1 >= totalPages}
                  onClick={() => setPage((p) => Math.min(totalPages - 1, p + 1))}
                  className="velo-btn !py-1 !px-2.5 !text-xs disabled:opacity-40"
                >
                  Next <ChevronRight className="h-3.5 w-3.5" />
                </button>
              </div>
            </div>
          )}
        </div>
      )}
    </div>
  );
};
