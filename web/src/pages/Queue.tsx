import React, { useMemo, useState } from 'react';
import {
  ArrowUpToLine,
  ChevronDown,
  ChevronRight,
  Edit3,
  Gauge,
  GripVertical,
  Layers,
  ListOrdered,
  Lock,
  Pause,
  Play,
  Plus,
  Search,
  ShieldCheck,
  Trash2,
  X,
  Zap,
} from 'lucide-react';
import { api } from '../api/client';
import type { CategoryConfig, JobFileRecord, JobView, UiPreferences } from '../api/types';
import {
  formatBytes,
  formatDuration,
  formatSpeed,
  ppLabel,
  priorityLabel,
  statusColor,
} from '../utils/format';

interface Props {
  queue: JobView[];
  paused: boolean;
  postprocPaused: boolean;
  seasonOrder: boolean;
  speedLimitKbps: number;
  categories: CategoryConfig[];
  scripts: string[];
  speedUnit: UiPreferences['speedUnit'];
  onOpenAdd: () => void;
  onToggleSeasonOrder: () => void;
  onRefresh: () => void;
  onToast: (kind: 'success' | 'error' | 'info', msg: string) => void;
}

export const Queue: React.FC<Props> = ({
  queue,
  paused,
  postprocPaused,
  seasonOrder,
  speedLimitKbps,
  categories,
  scripts,
  speedUnit,
  onOpenAdd,
  onToggleSeasonOrder,
  onRefresh,
  onToast,
}) => {
  const [search, setSearch] = useState('');
  const [catFilter, setCatFilter] = useState('all');
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [expanded, setExpanded] = useState<string | null>(null);
  const [filesMap, setFilesMap] = useState<Record<string, JobFileRecord[]>>({});
  const [editing, setEditing] = useState<JobView | null>(null);
  const [dragJobId, setDragJobId] = useState<string | null>(null);
  const [customCapMb, setCustomCapMb] = useState('');
  const [groupByShow, setGroupByShow] = useState<boolean>(() => {
    try {
      return localStorage.getItem('velonzb_group_shows') === '1';
    } catch {
      return false;
    }
  });
  const [expandedShows, setExpandedShows] = useState<Set<string>>(new Set());

  const toggleGroupByShow = () => {
    setGroupByShow((prev) => {
      const next = !prev;
      try {
        localStorage.setItem('velonzb_group_shows', next ? '1' : '0');
      } catch {
        // ignore
      }
      return next;
    });
  };

  const toggleShowExpanded = (key: string) => {
    setExpandedShows((prev) => {
      const next = new Set(prev);
      if (next.has(key)) next.delete(key);
      else next.add(key);
      return next;
    });
  };

  const filtered = useMemo(() => {
    const q = search.trim().toLowerCase();
    return queue.filter((j) => {
      if (catFilter !== 'all' && j.category.toLowerCase() !== catFilter.toLowerCase()) return false;
      if (q && !j.name.toLowerCase().includes(q) && !j.tags.some((t) => t.toLowerCase().includes(q)))
        return false;
      return true;
    });
  }, [queue, search, catFilter]);

  type QueueDisplayEntry =
    | { kind: 'job'; job: JobView }
    | { kind: 'show'; showKey: string; title: string; jobs: JobView[] };

  const displayEntries = useMemo<QueueDisplayEntry[]>(() => {
    if (!groupByShow) {
      return filtered.map((job) => ({ kind: 'job', job }));
    }
    const grouped = new Map<string, { title: string; jobs: JobView[] }>();
    for (const j of filtered) {
      if (j.show_key && j.show_group) {
        const ex = grouped.get(j.show_key);
        if (ex) ex.jobs.push(j);
        else grouped.set(j.show_key, { title: j.show_group, jobs: [j] });
      }
    }
    const emitted = new Set<string>();
    const out: QueueDisplayEntry[] = [];
    for (const j of filtered) {
      if (j.show_key) {
        const grp = grouped.get(j.show_key);
        if (grp && grp.jobs.length >= 2) {
          if (!emitted.has(j.show_key)) {
            emitted.add(j.show_key);
            out.push({ kind: 'show', showKey: j.show_key, title: grp.title, jobs: grp.jobs });
          }
          continue;
        }
      }
      out.push({ kind: 'job', job: j });
    }
    return out;
  }, [filtered, groupByShow]);

  const moveShowToTop = async (showTitle: string, showJobs: JobView[]) => {
    const showIdSet = new Set(showJobs.map((j) => j.id));
    const orderedIds = [
      ...queue.filter((j) => showIdSet.has(j.id)).map((j) => j.id),
      ...queue.filter((j) => !showIdSet.has(j.id)).map((j) => j.id),
    ];
    try {
      await api.reorderQueue(orderedIds);
      onRefresh();
      onToast('info', `Moved "${showTitle}" (${showJobs.length} eps) to top of queue`);
    } catch (e) {
      onToast('error', e instanceof Error ? e.message : 'Failed moving show to top');
    }
  };

  const showBatchOp = async (
    op: 'pause' | 'resume' | 'delete',
    showTitle: string,
    showJobs: JobView[],
  ) => {
    if (
      op === 'delete' &&
      !confirm(`Delete all ${showJobs.length} queued episode(s) of "${showTitle}" and their incomplete files?`)
    ) {
      return;
    }
    for (const j of showJobs) {
      if (op === 'pause') await api.pauseJob(j.id);
      else if (op === 'resume') await api.resumeJob(j.id);
      else await api.deleteJob(j.id, true);
    }
    onRefresh();
    onToast(
      'info',
      op === 'pause'
        ? `Paused ${showJobs.length} episode(s) of "${showTitle}"`
        : op === 'resume'
          ? `Resumed ${showJobs.length} episode(s) of "${showTitle}"`
          : `Deleted ${showJobs.length} episode(s) of "${showTitle}"`,
    );
  };

  const toggleExpand = async (id: string) => {
    if (expanded === id) {
      setExpanded(null);
      return;
    }
    setExpanded(id);
    try {
      const files = await api.getJobFiles(id);
      setFilesMap((m) => ({ ...m, [id]: files }));
    } catch (e) {
      onToast('error', e instanceof Error ? e.message : 'Failed loading files');
    }
  };

  const handleDropReorder = async (targetId: string) => {
    if (!dragJobId || dragJobId === targetId) return;
    const ids = queue.map((j) => j.id);
    const from = ids.indexOf(dragJobId);
    const to = ids.indexOf(targetId);
    if (from < 0 || to < 0) return;
    const [moved] = ids.splice(from, 1);
    ids.splice(to, 0, moved);
    setDragJobId(null);
    try {
      await api.reorderQueue(ids);
      onRefresh();
    } catch (e) {
      onToast('error', e instanceof Error ? e.message : 'Reorder failed');
    }
  };

  const batchOp = async (op: 'pause' | 'resume' | 'delete') => {
    const ids = Array.from(selected);
    if (ids.length === 0) return;
    for (const id of ids) {
      if (op === 'pause') await api.pauseJob(id);
      else if (op === 'resume') await api.resumeJob(id);
      else await api.deleteJob(id, true);
    }
    setSelected(new Set());
    onRefresh();
    onToast('success', `${op} applied to ${ids.length} job(s)`);
  };

  const setCap = async (kbps: number) => {
    try {
      await api.setSpeedLimit({ kbps });
      onToast('info', kbps === 0 ? 'Speed limit cleared (unlimited)' : `Speed capped at ${(kbps / 1024).toFixed(1)} MiB/s`);
    } catch (e) {
      onToast('error', e instanceof Error ? e.message : 'Failed setting speed limit');
    }
  };

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h1 className="text-xl font-bold tracking-tight">Download Queue</h1>
          <p className="text-xs" style={{ color: 'var(--velo-muted)' }}>
            Drag rows to reorder · Expand any job to inspect segments & held PAR2 recovery volumes
          </p>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <button
            onClick={() => (paused ? api.resumeAll() : api.pauseAll())}
            className="velo-btn"
          >
            {paused ? <Play className="h-4 w-4 text-emerald-400" /> : <Pause className="h-4 w-4 text-amber-400" />}
            {paused ? 'Resume Queue' : 'Pause Queue'}
          </button>
          <select
            className="velo-input !py-1.5 !text-xs"
            value=""
            title="Timed auto-resume pause"
            onChange={async (e) => {
              const mins = Number(e.target.value);
              if (!mins) return;
              await api.pauseFor(mins);
              onToast('info', `Queue paused for ${mins >= 60 ? `${mins / 60}h` : `${mins}m`}`);
            }}
          >
            <option value="">Pause for...</option>
            <option value={15}>15 min</option>
            <option value={30}>30 min</option>
            <option value={60}>1 hour</option>
            <option value={120}>2 hours</option>
            <option value={240}>4 hours</option>
          </select>
          <button
            type="button"
            onClick={toggleGroupByShow}
            className="velo-btn !text-xs"
            style={
              groupByShow
                ? {
                    borderColor: 'var(--velo-accent)',
                    color: 'var(--velo-accent)',
                    backgroundColor: 'color-mix(in srgb, var(--velo-accent) 12%, transparent)',
                  }
                : undefined
            }
            title="Collapse episodes of the same TV/anime show into expandable groups with 1-click show controls"
          >
            <Layers className="h-3.5 w-3.5" />
            Group Shows
          </button>
          <button
            type="button"
            onClick={onToggleSeasonOrder}
            className="velo-btn !text-xs"
            style={
              seasonOrder
                ? {
                    borderColor: 'var(--velo-accent)',
                    color: 'var(--velo-accent)',
                    backgroundColor: 'color-mix(in srgb, var(--velo-accent) 12%, transparent)',
                  }
                : undefined
            }
            title="Auto-group TV & anime episodes per show in S01E01 → S01E02 → S02E01 order and immediately preempt later episodes"
          >
            <ListOrdered className="h-3.5 w-3.5" />
            Season Order: {seasonOrder ? 'ON' : 'OFF'}
          </button>
          <select
            className="velo-input !py-1.5 !text-xs"
            value=""
            title="Sort queue"
            onChange={async (e) => {
              const v = e.target.value;
              if (!v) return;
              const [sort, dir] = v.split(':') as [
                'name' | 'size' | 'avg_age' | 'priority' | 'episode',
                string,
              ];
              await api.sortQueue(sort, dir === 'desc');
              onRefresh();
              onToast(
                'info',
                sort === 'episode'
                  ? 'Sorted queue by season & episode order (S01E01 → ...)'
                  : `Sorted queue by ${sort} (${dir})`,
              );
            }}
          >
            <option value="">Sort queue...</option>
            <option value="episode:asc">Season &amp; Episode (S01E01 → ...)</option>
            <option value="name:asc">Name (A–Z)</option>
            <option value="size:asc">Size (Smallest first)</option>
            <option value="size:desc">Size (Largest first)</option>
            <option value="avg_age:asc">Age (Newest first)</option>
            <option value="priority:desc">Priority (Highest first)</option>
          </select>
          <button
            onClick={() => (postprocPaused ? api.resumePostProc() : api.pausePostProc())}
            className="velo-btn"
          >
            {postprocPaused ? 'Resume Post-Proc' : 'Pause Post-Proc'}
          </button>
          <button onClick={onOpenAdd} className="velo-btn velo-btn-primary">
            <Plus className="h-4 w-4" /> Add NZB
          </button>
        </div>
      </div>

      {/* Filters & quick bandwidth bar */}
      <div className="velo-card p-3 flex flex-wrap items-center justify-between gap-3">
        <div className="flex flex-wrap items-center gap-2">
          <div className="relative">
            <Search
              className="h-3.5 w-3.5 absolute left-2.5 top-1/2 -translate-y-1/2"
              style={{ color: 'var(--velo-muted)' }}
            />
            <input
              type="text"
              placeholder="Search queue or #tag..."
              className="velo-input !pl-8 !py-1.5 w-52"
              value={search}
              onChange={(e) => setSearch(e.target.value)}
            />
          </div>
          <div className="flex flex-wrap gap-1">
            {['all', ...categories.map((c) => c.name)].map((c) => (
              <button
                key={c}
                onClick={() => setCatFilter(c)}
                className="velo-btn !py-1 !px-2.5 !text-xs capitalize"
                style={
                  catFilter === c
                    ? { borderColor: 'var(--velo-accent)', color: 'var(--velo-accent)' }
                    : undefined
                }
              >
                {c}
              </button>
            ))}
          </div>
        </div>

        <div className="flex flex-wrap items-center gap-1.5 text-xs">
          <Gauge className="h-3.5 w-3.5 mr-0.5" style={{ color: 'var(--velo-muted)' }} />
          {[
            [0, '∞'],
            [5 * 1024, '5M'],
            [20 * 1024, '20M'],
            [50 * 1024, '50M'],
            [100 * 1024, '100M'],
          ].map(([kbps, lbl]) => (
            <button
              key={lbl as string}
              onClick={() => setCap(kbps as number)}
              className="velo-btn !py-1 !px-2 !text-xs"
              style={
                speedLimitKbps === kbps
                  ? { borderColor: 'var(--velo-accent)', color: 'var(--velo-accent)' }
                  : undefined
              }
            >
              {lbl as string}
            </button>
          ))}
          <form
            onSubmit={(e) => {
              e.preventDefault();
              const v = parseFloat(customCapMb);
              if (!Number.isNaN(v) && v >= 0) {
                setCap(Math.round(v * 1024));
                setCustomCapMb('');
              }
            }}
            className="flex items-center gap-1"
          >
            <input
              type="number"
              step="0.5"
              min="0"
              placeholder="MB/s"
              className="velo-input !py-1 !px-2 w-16 !text-xs"
              value={customCapMb}
              onChange={(e) => setCustomCapMb(e.target.value)}
            />
          </form>
        </div>
      </div>

      {selected.size > 0 && (
        <div
          className="velo-elevated px-4 py-2 flex items-center justify-between text-xs"
          style={{ borderColor: 'var(--velo-accent)' }}
        >
          <span>
            <strong>{selected.size}</strong> job(s) selected
          </span>
          <div className="flex items-center gap-2">
            <button onClick={() => batchOp('pause')} className="velo-btn !py-1 !text-xs">
              Pause Selected
            </button>
            <button onClick={() => batchOp('resume')} className="velo-btn !py-1 !text-xs">
              Resume Selected
            </button>
            <button onClick={() => batchOp('delete')} className="velo-btn velo-btn-danger !py-1 !text-xs">
              Delete Selected
            </button>
          </div>
        </div>
      )}

      {filtered.length === 0 ? (
        <div
          className="velo-card py-16 text-center text-sm"
          style={{ color: 'var(--velo-muted)' }}
        >
          No downloads in queue matching the current filter.
        </div>
      ) : (
        <div className="space-y-2">
          {displayEntries.map((entry) => {
            const renderJobCard = (job: JobView, nested = false) => {
              const col = statusColor(job.status);
              const isExp = expanded === job.id;
              const isSel = selected.has(job.id);
              const files = filesMap[job.id] || [];
              const displayPct =
                job.stage_progress > 0 && job.progress_percent >= 99.5
                  ? job.stage_progress
                  : job.progress_percent;
              const par2Rec = job.par2_recovery_bytes ?? 0;
              const par2UsedPct =
                job.missing_bytes > 0 && par2Rec > 0
                  ? Math.min(100, (job.missing_bytes / par2Rec) * 100)
                  : null;
              const par2Color =
                par2UsedPct === null
                  ? '#f59e0b'
                  : par2UsedPct >= 90
                    ? '#f43f5e'
                    : par2UsedPct >= 60
                      ? '#f59e0b'
                      : '#10b981';

              return (
                <div
                  key={job.id}
                  draggable
                  onDragStart={() => setDragJobId(job.id)}
                  onDragOver={(e) => e.preventDefault()}
                  onDrop={() => handleDropReorder(job.id)}
                  className={
                    nested
                      ? 'border-t overflow-hidden'
                      : 'velo-card velo-card-hover overflow-hidden'
                  }
                  style={nested ? { borderColor: 'var(--velo-border)' } : undefined}
                >
                  <div
                    className={nested ? 'px-4 pl-8 flex flex-col gap-2' : 'px-3.5 flex flex-col gap-2'}
                    style={{ paddingTop: 'var(--velo-row-py)', paddingBottom: 'var(--velo-row-py)' }}
                  >
                    <div className="flex items-center gap-2.5">
                      <GripVertical className="h-4 w-4 cursor-grab shrink-0 opacity-40 hover:opacity-80" />
                      <input
                        type="checkbox"
                        checked={isSel}
                        onChange={(e) => {
                          const next = new Set(selected);
                          if (e.target.checked) next.add(job.id);
                          else next.delete(job.id);
                          setSelected(next);
                        }}
                      />
                      <button
                        onClick={() => toggleExpand(job.id)}
                        className="opacity-70 hover:opacity-100 cursor-pointer"
                      >
                        {isExp ? (
                          <ChevronDown className="h-4 w-4" />
                        ) : (
                          <ChevronRight className="h-4 w-4" />
                        )}
                      </button>

                      <div className="flex-1 min-w-0">
                        <div className="flex items-center gap-2">
                          {job.episode_tag && (
                            <span
                              className="velo-badge !text-[10px] font-mono shrink-0"
                              style={{
                                backgroundColor: 'color-mix(in srgb, var(--velo-accent) 16%, transparent)',
                                color: 'var(--velo-accent)',
                              }}
                            >
                              {job.episode_tag}
                            </span>
                          )}
                          <span className="font-semibold text-sm truncate">{job.name}</span>
                          {job.password && (
                            <span title="Password protected">
                              <Lock className="h-3.5 w-3.5 text-amber-400 shrink-0" />
                            </span>
                          )}
                          {job.direct_unpack && (
                            <span title="Direct-Unpack armed">
                              <Zap className="h-3.5 w-3.5 shrink-0" style={{ color: 'var(--velo-accent)' }} />
                            </span>
                          )}
                        </div>
                        <div
                          className="flex flex-wrap items-center gap-2 text-[11px] mt-0.5"
                          style={{ color: 'var(--velo-muted)' }}
                        >
                          <span
                            className="velo-badge uppercase !text-[10px]"
                            style={{ backgroundColor: `${col}22`, color: col }}
                          >
                            {job.status.replace('_', ' ')}
                          </span>
                          <span
                            className="velo-badge !text-[10px]"
                            style={{ backgroundColor: 'var(--velo-elevated)' }}
                          >
                            {job.category}
                          </span>
                          <span>{priorityLabel(job.priority)}</span>
                          <span>{ppLabel(job.pp_option)}</span>
                          <span className="tabular-nums">
                            {job.files_completed}/{job.files_total} files · {job.completed_segments}/
                            {job.total_segments} segs
                          </span>
                          <span className="tabular-nums">Age {job.avg_age_days.toFixed(0)}d</span>
                          <span
                            className="inline-flex items-center gap-0.5 tabular-nums"
                            style={{ color: job.health_percent < 98 ? '#f59e0b' : '#10b981' }}
                          >
                            <ShieldCheck className="h-3 w-3" /> {job.health_percent.toFixed(1)}%
                          </span>
                          {job.missing_bytes > 0 && (
                            <span
                              className="inline-flex items-center gap-1.5 px-1.5 py-0.5 rounded text-[10px] font-medium tabular-nums"
                              style={{
                                backgroundColor: `${par2Color}1a`,
                                color: par2Color,
                                border: `1px solid ${par2Color}40`,
                              }}
                              title={
                                par2Rec > 0
                                  ? `Missing ${formatBytes(job.missing_bytes)} out of ${formatBytes(par2Rec)} available PAR2 recovery (${par2UsedPct?.toFixed(0)}% used)`
                                  : `Missing ${formatBytes(job.missing_bytes)} (no explicit PAR2 recovery volumes detected yet)`
                              }
                            >
                              <span>
                                {par2Rec > 0
                                  ? `PAR2: ${formatBytes(job.missing_bytes)} / ${formatBytes(par2Rec)}`
                                  : `Missing ${formatBytes(job.missing_bytes)}`}
                              </span>
                              {par2UsedPct !== null && (
                                <span className="w-10 h-1.5 rounded-full overflow-hidden bg-black/30 inline-block">
                                  <span
                                    className="block h-full rounded-full"
                                    style={{ width: `${par2UsedPct}%`, backgroundColor: par2Color }}
                                  />
                                </span>
                              )}
                            </span>
                          )}
                          {job.par2_held_bytes > 0 && job.missing_bytes === 0 && (
                            <span className="text-emerald-400">
                              {formatBytes(job.par2_held_bytes)} PAR2 deferred
                            </span>
                          )}
                          {job.tags.map((t) => (
                            <span
                              key={t}
                              className="velo-badge !text-[10px]"
                              style={{
                                border: '1px solid var(--velo-border)',
                                color: 'var(--velo-accent)',
                              }}
                            >
                              #{t}
                            </span>
                          ))}
                        </div>
                      </div>

                      <div className="hidden md:flex flex-col items-end text-xs tabular-nums shrink-0 mr-2">
                        <span className="font-semibold">
                          {formatBytes(job.downloaded_bytes)} / {formatBytes(job.total_bytes)}
                        </span>
                        <span style={{ color: 'var(--velo-muted)' }}>
                          {job.speed_bps > 0
                            ? `${formatSpeed(job.speed_bps, speedUnit)} · ETA ${formatDuration(job.eta_secs)}`
                            : job.stage_message || job.direct_unpack_status || 'Waiting'}
                        </span>
                      </div>

                      <div className="flex items-center gap-1 shrink-0">
                        {job.status === 'paused' ? (
                          <button
                            onClick={() => api.resumeJob(job.id).then(onRefresh)}
                            className="velo-btn !p-1.5"
                            title="Resume"
                          >
                            <Play className="h-3.5 w-3.5" />
                          </button>
                        ) : (
                          <button
                            onClick={() => api.pauseJob(job.id).then(onRefresh)}
                            className="velo-btn !p-1.5"
                            title="Pause"
                          >
                            <Pause className="h-3.5 w-3.5" />
                          </button>
                        )}
                        <button
                          onClick={() => setEditing(job)}
                          className="velo-btn !p-1.5"
                          title="Edit job options"
                        >
                          <Edit3 className="h-3.5 w-3.5" />
                        </button>
                        <button
                          onClick={() =>
                            api.deleteJob(job.id, true).then(() => {
                              onToast('info', `Removed "${job.name}"`);
                              onRefresh();
                            })
                          }
                          className="velo-btn velo-btn-danger !p-1.5"
                          title="Delete job & files"
                        >
                          <Trash2 className="h-3.5 w-3.5" />
                        </button>
                      </div>
                    </div>

                    <div className="flex items-center gap-2 pl-12">
                      <div
                        className="flex-1 h-1.5 rounded-full overflow-hidden"
                        style={{ backgroundColor: 'var(--velo-bg)' }}
                      >
                        <div
                          className="h-full rounded-full transition-all duration-300"
                          style={{
                            width: `${displayPct}%`,
                            backgroundColor: col,
                          }}
                        />
                      </div>
                      <span className="text-[11px] tabular-nums w-11 text-right">
                        {displayPct.toFixed(1)}%
                      </span>
                    </div>
                  </div>

                  {isExp && (
                    <div
                      className="border-t px-4 py-3 text-xs overflow-x-auto"
                      style={{ borderColor: 'var(--velo-border)', backgroundColor: 'var(--velo-bg)' }}
                    >
                      <table className="w-full text-left">
                        <thead>
                          <tr style={{ color: 'var(--velo-muted)' }}>
                            <th className="pb-2 pr-3 font-medium">Filename</th>
                            <th className="pb-2 pr-3 font-medium">Type</th>
                            <th className="pb-2 pr-3 font-medium">Size</th>
                            <th className="pb-2 pr-3 font-medium">Segments</th>
                            <th className="pb-2 pr-3 font-medium">State</th>
                            <th className="pb-2 text-right font-medium">Action</th>
                          </tr>
                        </thead>
                        <tbody className="divide-y" style={{ borderColor: 'var(--velo-border)' }}>
                          {files.map((f) => (
                            <tr key={f.id} style={{ borderColor: 'var(--velo-border)' }}>
                              <td className="py-1.5 pr-3 font-mono text-[11px]">{f.filename}</td>
                              <td className="py-1.5 pr-3 opacity-75">
                                {f.kind}
                                {f.par2_blocks > 0 ? ` (+${f.par2_blocks} blk)` : ''}
                              </td>
                              <td className="py-1.5 pr-3 tabular-nums">{formatBytes(f.total_bytes)}</td>
                              <td className="py-1.5 pr-3 tabular-nums">
                                {f.completed_segments}/{f.total_segments}
                                {f.missing_segments > 0 && (
                                  <span className="text-rose-400 ml-1">(-{f.missing_segments})</span>
                                )}
                              </td>
                              <td className="py-1.5 pr-3">
                                {f.completed ? (
                                  <span className="text-emerald-400">
                                    {f.crc_valid === false ? 'CRC mismatch' : 'Verified'}
                                  </span>
                                ) : f.held ? (
                                  <span className="text-cyan-400">PAR2 Held</span>
                                ) : f.paused ? (
                                  <span className="text-amber-400">Paused</span>
                                ) : (
                                  <span className="opacity-70">Pending</span>
                                )}
                              </td>
                              <td className="py-1.5 text-right space-x-1">
                                {!f.completed && !f.held && (
                                  <button
                                    onClick={async () => {
                                      await api.setFilePaused(job.id, f.id, !f.paused);
                                      const updated = await api.getJobFiles(job.id);
                                      setFilesMap((m) => ({ ...m, [job.id]: updated }));
                                    }}
                                    className="velo-btn !py-0.5 !px-2 !text-[10px]"
                                  >
                                    {f.paused ? 'Resume' : 'Pause'}
                                  </button>
                                )}
                                {!f.completed && (
                                  <button
                                    onClick={async () => {
                                      await api.deleteJobFile(job.id, f.id);
                                      const updated = await api.getJobFiles(job.id);
                                      setFilesMap((m) => ({ ...m, [job.id]: updated }));
                                    }}
                                    className="velo-btn velo-btn-danger !py-0.5 !px-1.5 !text-[10px]"
                                    title="Skip/remove file from job"
                                  >
                                    ×
                                  </button>
                                )}
                              </td>
                            </tr>
                          ))}
                        </tbody>
                      </table>
                    </div>
                  )}
                </div>
              );
            };

            if (entry.kind === 'job') {
              return renderJobCard(entry.job, false);
            }

            const isShowOpen = expandedShows.has(entry.showKey);
            const totalBytes = entry.jobs.reduce((acc, j) => acc + j.total_bytes, 0);
            const doneBytes = entry.jobs.reduce((acc, j) => acc + j.downloaded_bytes, 0);
            const speedBps = entry.jobs.reduce((acc, j) => acc + j.speed_bps, 0);
            const allPaused = entry.jobs.every((j) => j.status === 'paused');
            const activeCount = entry.jobs.filter(
              (j) => j.status === 'downloading' || j.status === 'extracting' || j.status === 'moving',
            ).length;
            const tags = entry.jobs.map((j) => j.episode_tag).filter(Boolean) as string[];
            const epRange =
              tags.length >= 2 && tags[0] !== tags[tags.length - 1]
                ? `${tags[0]} → ${tags[tags.length - 1]}`
                : tags[0] || '';
            const grpPct = totalBytes > 0 ? Math.min(100, (doneBytes / totalBytes) * 100) : 0;

            return (
              <div key={`show-${entry.showKey}`} className="velo-card overflow-hidden">
                <div
                  className="px-3.5 py-3 flex flex-col gap-2 cursor-pointer hover:bg-white/[0.02] transition-colors"
                  onClick={() => toggleShowExpanded(entry.showKey)}
                >
                  <div className="flex items-center gap-2.5">
                    {isShowOpen ? (
                      <ChevronDown className="h-4 w-4 shrink-0" style={{ color: 'var(--velo-accent)' }} />
                    ) : (
                      <ChevronRight className="h-4 w-4 shrink-0" style={{ color: 'var(--velo-accent)' }} />
                    )}
                    <Layers className="h-4 w-4 shrink-0" style={{ color: 'var(--velo-accent)' }} />
                    <div className="flex-1 min-w-0">
                      <div className="flex flex-wrap items-center gap-2">
                        <span className="font-bold text-sm truncate">{entry.title}</span>
                        <span
                          className="velo-badge !text-[10px]"
                          style={{
                            backgroundColor: 'color-mix(in srgb, var(--velo-accent) 16%, transparent)',
                            color: 'var(--velo-accent)',
                          }}
                        >
                          {entry.jobs.length} episodes
                        </span>
                        {epRange && (
                          <span
                            className="velo-badge !text-[10px] font-mono"
                            style={{ backgroundColor: 'var(--velo-elevated)' }}
                          >
                            {epRange}
                          </span>
                        )}
                        {activeCount > 0 && (
                          <span className="velo-badge !text-[10px] bg-emerald-500/20 text-emerald-300">
                            {activeCount} active
                          </span>
                        )}
                        {allPaused && (
                          <span className="velo-badge !text-[10px] bg-amber-500/20 text-amber-300">
                            Paused
                          </span>
                        )}
                      </div>
                      <div className="text-[11px] mt-0.5 tabular-nums" style={{ color: 'var(--velo-muted)' }}>
                        {formatBytes(doneBytes)} / {formatBytes(totalBytes)}
                        {speedBps > 0 ? ` · ${formatSpeed(speedBps, speedUnit)}` : ''}
                        {' · '}Click to {isShowOpen ? 'collapse' : 'expand'} episodes
                      </div>
                    </div>

                    <div
                      className="flex items-center gap-1 shrink-0"
                      onClick={(e) => e.stopPropagation()}
                    >
                      <button
                        type="button"
                        onClick={() => moveShowToTop(entry.title, entry.jobs)}
                        className="velo-btn !p-1.5"
                        title={`Move all ${entry.jobs.length} episodes of "${entry.title}" to top of queue`}
                      >
                        <ArrowUpToLine className="h-3.5 w-3.5" />
                      </button>
                      <button
                        type="button"
                        onClick={() =>
                          showBatchOp(allPaused ? 'resume' : 'pause', entry.title, entry.jobs)
                        }
                        className="velo-btn !p-1.5"
                        title={allPaused ? `Resume all "${entry.title}"` : `Pause all "${entry.title}"`}
                      >
                        {allPaused ? (
                          <Play className="h-3.5 w-3.5 text-emerald-400" />
                        ) : (
                          <Pause className="h-3.5 w-3.5 text-amber-400" />
                        )}
                      </button>
                      <button
                        type="button"
                        onClick={() => showBatchOp('delete', entry.title, entry.jobs)}
                        className="velo-btn velo-btn-danger !p-1.5"
                        title={`Delete all ${entry.jobs.length} queued episodes of "${entry.title}"`}
                      >
                        <Trash2 className="h-3.5 w-3.5" />
                      </button>
                    </div>
                  </div>

                  <div className="flex items-center gap-2 pl-7">
                    <div
                      className="flex-1 h-1.5 rounded-full overflow-hidden"
                      style={{ backgroundColor: 'var(--velo-bg)' }}
                    >
                      <div
                        className="h-full rounded-full transition-all duration-300"
                        style={{
                          width: `${grpPct}%`,
                          backgroundColor: allPaused ? '#f59e0b' : 'var(--velo-accent)',
                        }}
                      />
                    </div>
                    <span className="text-[11px] tabular-nums w-11 text-right">
                      {grpPct.toFixed(1)}%
                    </span>
                  </div>
                </div>

                {isShowOpen && (
                  <div style={{ backgroundColor: 'color-mix(in srgb, var(--velo-bg) 45%, transparent)' }}>
                    {entry.jobs.map((job) => renderJobCard(job, true))}
                  </div>
                )}
              </div>
            );
          })}
        </div>
      )}

      {editing && (
        <EditJobModal
          job={editing}
          categories={categories}
          scripts={scripts}
          onClose={() => setEditing(null)}
          onSaved={() => {
            setEditing(null);
            onRefresh();
            onToast('success', 'Job updated');
          }}
        />
      )}
    </div>
  );
};

const EditJobModal: React.FC<{
  job: JobView;
  categories: CategoryConfig[];
  scripts: string[];
  onClose: () => void;
  onSaved: () => void;
}> = ({ job, categories, scripts, onClose, onSaved }) => {
  const [name, setName] = useState(job.name);
  const [category, setCategory] = useState(job.category);
  const [priority, setPriority] = useState(job.priority);
  const [ppOption, setPpOption] = useState(job.pp_option);
  const [script, setScript] = useState(job.script || '');
  const [password, setPassword] = useState(job.password || '');
  const [tags, setTags] = useState(job.tags.join(', '));
  const [directUnpack, setDirectUnpack] = useState(job.direct_unpack);

  const save = async (e: React.FormEvent) => {
    e.preventDefault();
    await api.patchJob(job.id, {
      name,
      category,
      priority,
      pp_option: ppOption,
      script,
      password,
      tags: tags
        .split(',')
        .map((t) => t.trim())
        .filter(Boolean),
      direct_unpack: directUnpack,
    });
    onSaved();
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center p-4"
      style={{ backgroundColor: 'rgba(2,6,15,0.72)', backdropFilter: 'blur(5px)' }}
      onClick={onClose}
    >
      <form
        onSubmit={save}
        onClick={(e) => e.stopPropagation()}
        className="velo-card w-full max-w-md p-5 space-y-3 text-xs"
      >
        <div className="flex items-center justify-between">
          <h3 className="text-base font-semibold">Edit Queued Job</h3>
          <button type="button" onClick={onClose} className="velo-btn !p-1">
            <X className="h-4 w-4" />
          </button>
        </div>
        <label className="flex flex-col gap-1">
          <span style={{ color: 'var(--velo-muted)' }}>Name</span>
          <input className="velo-input" value={name} onChange={(e) => setName(e.target.value)} />
        </label>
        <div className="grid grid-cols-2 gap-2.5">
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
              <option value={3}>+Delete</option>
              <option value={2}>+Unpack</option>
              <option value={1}>+Repair</option>
              <option value={0}>Download Only</option>
            </select>
          </label>
          <label className="flex flex-col gap-1">
            <span style={{ color: 'var(--velo-muted)' }}>Script</span>
            <select
              className="velo-input"
              value={script}
              onChange={(e) => setScript(e.target.value)}
            >
              <option value="">None</option>
              {scripts.map((s) => (
                <option key={s} value={s}>
                  {s}
                </option>
              ))}
            </select>
          </label>
        </div>
        <label className="flex flex-col gap-1">
          <span style={{ color: 'var(--velo-muted)' }}>Password</span>
          <input
            className="velo-input"
            value={password}
            onChange={(e) => setPassword(e.target.value)}
          />
        </label>
        <label className="flex flex-col gap-1">
          <span style={{ color: 'var(--velo-muted)' }}>Tags (comma-separated)</span>
          <input className="velo-input" value={tags} onChange={(e) => setTags(e.target.value)} />
        </label>
        <label className="flex items-center gap-2 cursor-pointer pt-1">
          <input
            type="checkbox"
            checked={directUnpack}
            onChange={(e) => setDirectUnpack(e.target.checked)}
          />
          <span>Direct-Unpack enabled</span>
        </label>
        <div className="flex justify-end gap-2 pt-2">
          <button type="button" onClick={onClose} className="velo-btn">
            Cancel
          </button>
          <button type="submit" className="velo-btn velo-btn-primary">
            Save Changes
          </button>
        </div>
      </form>
    </div>
  );
};
