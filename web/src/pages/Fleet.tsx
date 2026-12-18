import React, { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import {
  Activity,
  AlertTriangle,
  ArrowUpRight,
  CheckCircle2,
  CircleArrowUp,
  Download,
  ExternalLink,
  Gauge,
  HardDrive,
  History as HistoryIcon,
  Network,
  Pause,
  Play,
  Plus,
  RefreshCw,
  RotateCcw,
  Search,
  Server,
  Settings,
  ShieldAlert,
  ShieldCheck,
  Trash2,
  XCircle,
} from 'lucide-react';
import { api } from '../api/client';
import type {
  FleetInstanceSummary,
  FleetOverview,
  PageId,
  UiPreferences,
} from '../api/types';
import {
  formatBytes,
  formatDuration,
  formatRelativeTime,
  formatSpeed,
  statusColor,
} from '../utils/format';

interface Props {
  speedUnit: UiPreferences['speedUnit'];
  refreshGlow: boolean;
  onSelectInstance: (instanceId: string | null, page?: PageId) => void;
  onAddNzbForInstance: (instanceId: string | null) => void;
  onManageInstances: () => void;
  onFleetMutated: () => void;
  onToast: (kind: 'success' | 'error' | 'info', msg: string) => void;
}

interface FleetSpeedPoint {
  ts: number;
  totalBps: number;
  diskBps: number;
  perInstance: Record<string, number>;
}

const INSTANCE_COLORS = ['#22d3ee', '#818cf8', '#10b981', '#f59e0b', '#f43f5e', '#a78bfa'];

const SPEED_CAP_PRESETS: { label: string; kbps: number }[] = [
  { label: 'Unlimited', kbps: 0 },
  { label: '100 MB/s', kbps: 100 * 1024 },
  { label: '50 MB/s', kbps: 50 * 1024 },
  { label: '25 MB/s', kbps: 25 * 1024 },
  { label: '10 MB/s', kbps: 10 * 1024 },
  { label: '5 MB/s', kbps: 5 * 1024 },
];

export const Fleet: React.FC<Props> = ({
  speedUnit,
  refreshGlow,
  onSelectInstance,
  onAddNzbForInstance,
  onManageInstances,
  onFleetMutated,
  onToast,
}) => {
  const [overview, setOverview] = useState<FleetOverview | null>(null);
  const [speedSeries, setSpeedSeries] = useState<FleetSpeedPoint[]>([]);
  const [loading, setLoading] = useState(true);
  const [busyAction, setBusyAction] = useState(false);
  const [instanceFilter, setInstanceFilter] = useState<string>('all');
  const [queueSearch, setQueueSearch] = useState('');
  const [historyFilter, setHistoryFilter] = useState<'all' | 'completed' | 'failed'>('all');
  const [hoverIdx, setHoverIdx] = useState<number | null>(null);
  const inFlightRef = useRef(false);

  const fetchOverview = useCallback(async () => {
    if (inFlightRef.current) return;
    inFlightRef.current = true;
    try {
      const data = await api.getFleetOverview(30);
      setOverview(data);
      setSpeedSeries((prev) => {
        const perInstance: Record<string, number> = {};
        for (const inst of data.instances) {
          perInstance[inst.id] = inst.online ? inst.speed_bps : 0;
        }
        const pt: FleetSpeedPoint = {
          ts: data.timestamp,
          totalBps: data.combined_speed_bps,
          diskBps: data.combined_disk_write_bps,
          perInstance,
        };
        if (prev.length > 0 && prev[prev.length - 1].ts === pt.ts) {
          return [...prev.slice(0, -1), pt];
        }
        return [...prev.slice(-59), pt];
      });
    } catch {
      // keep previous snapshot on transient errors
    } finally {
      inFlightRef.current = false;
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    fetchOverview();
    const timer = window.setInterval(fetchOverview, 2000);
    return () => window.clearInterval(timer);
  }, [fetchOverview]);

  const colorMap = useMemo(() => {
    const m: Record<string, string> = {};
    (overview?.instances || []).forEach((inst, idx) => {
      m[inst.id] = INSTANCE_COLORS[idx % INSTANCE_COLORS.length];
    });
    return m;
  }, [overview?.instances]);

  const instances = overview?.instances ?? [];
  const onlineInstances = instances.filter((i) => i.online);
  const updatableInstances = onlineInstances.filter((i) => Boolean(i.update_available));
  const anyUnpaused = onlineInstances.some((i) => !i.paused);
  const anyPaused = onlineInstances.some((i) => i.paused);

  const filteredJobs = useMemo(() => {
    const q = queueSearch.trim().toLowerCase();
    return (overview?.jobs || []).filter((item) => {
      if (instanceFilter !== 'all' && item.instance_id !== instanceFilter) return false;
      if (!q) return true;
      return (
        item.job.name.toLowerCase().includes(q) ||
        item.job.category.toLowerCase().includes(q) ||
        item.instance_name.toLowerCase().includes(q)
      );
    });
  }, [overview?.jobs, instanceFilter, queueSearch]);

  const filteredHistory = useMemo(() => {
    return (overview?.recent_history || []).filter((item) => {
      if (instanceFilter !== 'all' && item.instance_id !== instanceFilter) return false;
      if (historyFilter === 'completed' && item.record.status !== 'completed') return false;
      if (historyFilter === 'failed' && item.record.status !== 'failed') return false;
      return true;
    });
  }, [overview?.recent_history, instanceFilter, historyFilter]);

  const handleFleetPauseResume = async (pause: boolean) => {
    setBusyAction(true);
    try {
      const results = pause ? await api.fleetPauseAll() : await api.fleetResumeAll();
      const okCount = results.filter((r) => r.ok).length;
      onToast(
        okCount === results.length ? 'success' : 'info',
        `${pause ? 'Paused' : 'Resumed'} ${okCount}/${results.length} instance(s)`,
      );
      await fetchOverview();
      onFleetMutated();
    } catch (e) {
      onToast('error', e instanceof Error ? e.message : 'Fleet action failed');
    } finally {
      setBusyAction(false);
    }
  };

  const handleCheckAllUpdates = async () => {
    setBusyAction(true);
    try {
      const results = await api.fleetCheckUpdates();
      const summary = results.map((r) => `${r.name}: ${r.message}`).join(' · ');
      onToast('info', summary);
      await fetchOverview();
      onFleetMutated();
    } catch (e) {
      onToast('error', e instanceof Error ? e.message : 'Update check failed');
    } finally {
      setBusyAction(false);
    }
  };

  const handleUpdateAll = async () => {
    if (
      !confirm(
        `Start verified self-update (waiting for active downloads to finish) on ${updatableInstances.length} instance(s)?`,
      )
    ) {
      return;
    }
    setBusyAction(true);
    try {
      const results = await api.fleetUpdateAll(true);
      const okCount = results.filter((r) => r.ok).length;
      const summary = results.map((r) => `${r.name}: ${r.message}`).join(' · ');
      onToast(okCount === results.length ? 'success' : 'info', summary);
      await fetchOverview();
      onFleetMutated();
    } catch (e) {
      onToast('error', e instanceof Error ? e.message : 'Fleet update failed');
    } finally {
      setBusyAction(false);
    }
  };

  const handleInstancePauseToggle = async (inst: FleetInstanceSummary) => {
    try {
      if (inst.paused) {
        await api.instanceResumeAll(inst.id);
        onToast('info', `Resumed ${inst.name}`);
      } else {
        await api.instancePauseAll(inst.id);
        onToast('info', `Paused ${inst.name}`);
      }
      await fetchOverview();
      onFleetMutated();
    } catch (e) {
      onToast('error', e instanceof Error ? e.message : `Failed toggling ${inst.name}`);
    }
  };

  const handleInstanceSpeedCap = async (inst: FleetInstanceSummary, kbps: number) => {
    try {
      await api.instanceSetSpeedLimit(inst.id, kbps);
      onToast(
        'info',
        kbps === 0
          ? `${inst.name}: Speed cap set to Unlimited`
          : `${inst.name}: Speed cap set to ${Math.round(kbps / 1024)} MB/s`,
      );
      await fetchOverview();
    } catch (e) {
      onToast('error', e instanceof Error ? e.message : `Failed setting speed cap on ${inst.name}`);
    }
  };

  const handleInstanceUpdate = async (inst: FleetInstanceSummary) => {
    if (
      !confirm(
        `Install verified update v${inst.update_available} on ${inst.name} (waits for active jobs to finish)?`,
      )
    ) {
      return;
    }
    try {
      await api.instanceApplyUpdate(inst.id, true);
      onToast('success', `Started self-update to v${inst.update_available} on ${inst.name}`);
      await fetchOverview();
      onFleetMutated();
    } catch (e) {
      onToast('error', e instanceof Error ? e.message : `Update failed on ${inst.name}`);
    }
  };

  const handleJobAction = async (
    instanceId: string,
    jobId: string,
    action: 'pause' | 'resume' | 'delete',
  ) => {
    try {
      if (action === 'pause') {
        await api.instancePauseJob(instanceId, jobId);
      } else if (action === 'resume') {
        await api.instanceResumeJob(instanceId, jobId);
      } else {
        await api.instanceDeleteJob(instanceId, jobId, true);
        onToast('info', 'Job removed');
      }
      await fetchOverview();
    } catch (e) {
      onToast('error', e instanceof Error ? e.message : 'Job action failed');
    }
  };

  const handleHistoryAction = async (
    instanceId: string,
    histId: string,
    action: 'retry' | 'delete',
  ) => {
    try {
      if (action === 'retry') {
        await api.instanceRetryHistory(instanceId, histId);
        onToast('success', 'Job re-queued');
      } else {
        await api.instanceDeleteHistory(instanceId, histId, false);
        onToast('info', 'History item deleted');
      }
      await fetchOverview();
    } catch (e) {
      onToast('error', e instanceof Error ? e.message : 'History action failed');
    }
  };

  // Build rolling 60-sample SVG chart geometry
  const chartW = 760;
  const chartH = 170;
  const padL = 8;
  const padR = 8;
  const padT = 14;
  const padB = 22;
  const innerW = chartW - padL - padR;
  const innerH = chartH - padT - padB;

  const chartPoints = useMemo(() => {
    const windowSize = 60;
    if (speedSeries.length >= windowSize) return speedSeries.slice(-windowSize);
    const pad = windowSize - speedSeries.length;
    const firstTs = speedSeries[0]?.ts ?? Math.floor(Date.now() / 1000);
    const out: FleetSpeedPoint[] = [];
    for (let i = pad; i > 0; i--) {
      out.push({ ts: firstTs - i * 2, totalBps: 0, diskBps: 0, perInstance: {} });
    }
    return [...out, ...speedSeries];
  }, [speedSeries]);

  const chartStats = useMemo(() => {
    let peak = 0;
    let sum = 0;
    let nonZero = 0;
    for (const p of chartPoints) {
      if (p.totalBps > peak) peak = p.totalBps;
      if (p.totalBps > 0) {
        sum += p.totalBps;
        nonZero++;
      }
    }
    return {
      peak,
      avg: nonZero > 0 ? sum / nonZero : 0,
      maxY: Math.max(peak * 1.15, 1024 * 1024),
    };
  }, [chartPoints]);

  const xAt = (i: number) =>
    padL + (chartPoints.length <= 1 ? innerW : (i / (chartPoints.length - 1)) * innerW);
  const yAt = (bps: number) =>
    padT + innerH - Math.min(1, Math.max(0, bps / chartStats.maxY)) * innerH;

  const totalLinePath = chartPoints
    .map((p, i) => `${i === 0 ? 'M' : 'L'}${xAt(i).toFixed(1)},${yAt(p.totalBps).toFixed(1)}`)
    .join(' ');
  const totalAreaPath = `${totalLinePath} L${xAt(chartPoints.length - 1).toFixed(1)},${(padT + innerH).toFixed(1)} L${padL},${(padT + innerH).toFixed(1)} Z`;

  const hovered = hoverIdx !== null ? chartPoints[hoverIdx] : null;

  const combinedSpeed = overview?.combined_speed_bps ?? 0;
  const combinedRemaining = overview?.combined_queue_remaining_bytes ?? 0;
  const combinedEta =
    combinedSpeed > 0 && combinedRemaining > 0 ? combinedRemaining / combinedSpeed : null;

  if (loading && !overview) {
    return (
      <div className="velo-card p-10 text-center space-y-2">
        <RefreshCw className="h-6 w-6 mx-auto animate-spin" style={{ color: 'var(--velo-accent)' }} />
        <div className="text-sm font-medium">Loading Shared Fleet Dashboard...</div>
      </div>
    );
  }

  return (
    <div className="space-y-5">
      {/* Header & Fleet Bulk Toolbar */}
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <div className="flex items-center gap-2.5">
            <h1 className="text-xl font-bold tracking-tight flex items-center gap-2">
              <Network className="h-5 w-5" style={{ color: 'var(--velo-accent)' }} />
              Shared Fleet Dashboard
            </h1>
            <span
              className="velo-badge !text-[11px] flex items-center gap-1.5"
              style={{
                backgroundColor: 'color-mix(in srgb, var(--velo-accent) 14%, transparent)',
                color: 'var(--velo-accent)',
              }}
            >
              <span className="h-1.5 w-1.5 rounded-full bg-emerald-400 animate-pulse" />
              {overview?.online_count ?? 1}/{overview?.total_count ?? 1} Online · Live 2s
            </span>
          </div>
          <p className="text-xs mt-0.5" style={{ color: 'var(--velo-muted)' }}>
            Unified real-time throughput, queues, history, and one-click in-tab control across all linked VeloNZB instances.
          </p>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          {anyUnpaused && (
            <button
              type="button"
              disabled={busyAction}
              onClick={() => handleFleetPauseResume(true)}
              className="velo-btn !text-xs"
            >
              <Pause className="h-3.5 w-3.5 text-amber-400" /> Pause All
            </button>
          )}
          {anyPaused && (
            <button
              type="button"
              disabled={busyAction}
              onClick={() => handleFleetPauseResume(false)}
              className="velo-btn !text-xs"
            >
              <Play className="h-3.5 w-3.5 text-emerald-400" /> Resume All
            </button>
          )}
          <button
            type="button"
            disabled={busyAction}
            onClick={handleCheckAllUpdates}
            className="velo-btn !text-xs"
          >
            <RefreshCw className={`h-3.5 w-3.5 ${busyAction ? 'animate-spin' : ''}`} /> Check Updates
          </button>
          {updatableInstances.length > 0 && (
            <button
              type="button"
              disabled={busyAction}
              onClick={handleUpdateAll}
              className="velo-btn velo-btn-primary !text-xs"
            >
              <CircleArrowUp className="h-3.5 w-3.5" /> Update All ({updatableInstances.length})
            </button>
          )}
          <button type="button" onClick={onManageInstances} className="velo-btn !text-xs">
            <Settings className="h-3.5 w-3.5" /> Configure Fleet
          </button>
        </div>
      </div>

      {/* Combined Hero KPI Strip */}
      <div className="grid grid-cols-2 lg:grid-cols-4 gap-3">
        <div
          className={`velo-card p-4 flex flex-col gap-1.5 ${
            combinedSpeed > 0 && refreshGlow ? 'velo-accent-glow' : ''
          }`}
        >
          <div className="flex items-center justify-between text-xs" style={{ color: 'var(--velo-muted)' }}>
            <span>Combined Throughput</span>
            <Gauge className="h-4 w-4" style={{ color: 'var(--velo-accent)' }} />
          </div>
          <div className="text-2xl font-bold tabular-nums tracking-tight">
            {formatSpeed(combinedSpeed, speedUnit)}
          </div>
          <div className="text-[11px] flex items-center gap-2 tabular-nums" style={{ color: 'var(--velo-muted)' }}>
            <span>Disk {formatSpeed(overview?.combined_disk_write_bps ?? 0, speedUnit)}</span>
            <span>·</span>
            <span>Today {formatBytes(overview?.combined_day_bytes ?? 0)}</span>
          </div>
        </div>

        <div className="velo-card p-4 flex flex-col gap-1.5">
          <div className="flex items-center justify-between text-xs" style={{ color: 'var(--velo-muted)' }}>
            <span>Combined Queue</span>
            <Download className="h-4 w-4" style={{ color: 'var(--velo-accent-2)' }} />
          </div>
          <div className="text-2xl font-bold tabular-nums tracking-tight">
            {formatBytes(combinedRemaining)}
          </div>
          <div className="text-[11px] tabular-nums" style={{ color: 'var(--velo-muted)' }}>
            {overview?.combined_queue_count ?? 0} job(s) · ETA {formatDuration(combinedEta)}
          </div>
        </div>

        <div className="velo-card p-4 flex flex-col gap-1.5">
          <div className="flex items-center justify-between text-xs" style={{ color: 'var(--velo-muted)' }}>
            <span>Fleet Connections</span>
            <Server className="h-4 w-4 text-emerald-400" />
          </div>
          <div className="text-2xl font-bold tabular-nums tracking-tight">
            {overview?.combined_active_connections ?? 0}{' '}
            <span className="text-sm font-normal" style={{ color: 'var(--velo-muted)' }}>
              / {overview?.combined_total_connections ?? 0}
            </span>
          </div>
          <div className="text-[11px] truncate" style={{ color: 'var(--velo-muted)' }}>
            Across {onlineInstances.length} active instance(s)
          </div>
        </div>

        <div className="velo-card p-4 flex flex-col gap-1.5">
          <div className="flex items-center justify-between text-xs" style={{ color: 'var(--velo-muted)' }}>
            <span>Fleet Health</span>
            <Activity className="h-4 w-4 text-sky-400" />
          </div>
          <div className="text-2xl font-bold tabular-nums tracking-tight">
            {overview?.online_count ?? 0}{' '}
            <span className="text-sm font-normal" style={{ color: 'var(--velo-muted)' }}>
              / {overview?.total_count ?? 0} online
            </span>
          </div>
          <div className="text-[11px]" style={{ color: 'var(--velo-muted)' }}>
            {updatableInstances.length > 0 ? (
              <span className="text-emerald-400 font-medium">
                {updatableInstances.length} update(s) ready to install
              </span>
            ) : (overview?.online_count ?? 0) < (overview?.total_count ?? 0) ? (
              <span className="text-rose-400">
                {(overview?.total_count ?? 0) - (overview?.online_count ?? 0)} instance(s) unreachable
              </span>
            ) : (
              <span>All linked instances healthy</span>
            )}
          </div>
        </div>
      </div>

      {/* Live Combined Multi-Instance Speed Graph */}
      <div className="velo-card p-4 space-y-2.5">
        <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
          <div className="flex flex-wrap items-center gap-4" style={{ color: 'var(--velo-muted)' }}>
            <span className="font-semibold" style={{ color: 'var(--velo-text)' }}>
              Live Fleet Throughput (2m)
            </span>
            <span>
              Peak:{' '}
              <strong className="tabular-nums" style={{ color: 'var(--velo-text)' }}>
                {formatSpeed(chartStats.peak, speedUnit)}
              </strong>
            </span>
            <span>
              Avg:{' '}
              <strong className="tabular-nums" style={{ color: 'var(--velo-text)' }}>
                {formatSpeed(chartStats.avg, speedUnit)}
              </strong>
            </span>
          </div>
          <div className="flex flex-wrap items-center gap-3">
            {instances.map((inst) => (
              <span key={inst.id} className="inline-flex items-center gap-1.5 text-[11px]">
                <span
                  className="h-2 w-2 rounded-full"
                  style={{ backgroundColor: colorMap[inst.id] }}
                />
                <span className="font-medium">{inst.name}</span>
                <span className="tabular-nums" style={{ color: 'var(--velo-muted)' }}>
                  ({inst.online ? formatSpeed(inst.speed_bps, speedUnit) : 'offline'})
                </span>
              </span>
            ))}
          </div>
        </div>

        <div className="relative w-full">
          <svg
            viewBox={`0 0 ${chartW} ${chartH}`}
            className="w-full overflow-visible select-none"
            style={{ height: chartH }}
            onMouseMove={(e) => {
              const rect = e.currentTarget.getBoundingClientRect();
              const ratio = (e.clientX - rect.left) / rect.width;
              const idx = Math.round(ratio * (chartPoints.length - 1));
              setHoverIdx(Math.max(0, Math.min(chartPoints.length - 1, idx)));
            }}
            onMouseLeave={() => setHoverIdx(null)}
          >
            <defs>
              <linearGradient id="fleetSpeedGrad" x1="0" y1="0" x2="0" y2="1">
                <stop offset="0%" stopColor="var(--velo-accent)" stopOpacity="0.34" />
                <stop offset="100%" stopColor="var(--velo-accent)" stopOpacity="0.01" />
              </linearGradient>
            </defs>

            {[0.25, 0.5, 0.75, 1].map((frac) => {
              const y = padT + innerH * (1 - frac);
              return (
                <g key={frac}>
                  <line
                    x1={padL}
                    y1={y}
                    x2={chartW - padR}
                    y2={y}
                    stroke="var(--velo-border)"
                    strokeDasharray="3 4"
                    strokeWidth="1"
                  />
                  <text x={padL + 4} y={y - 4} fontSize="10" fill="var(--velo-muted)" opacity="0.75">
                    {formatSpeed(chartStats.maxY * frac, speedUnit)}
                  </text>
                </g>
              );
            })}

            <line
              x1={padL}
              y1={padT + innerH}
              x2={chartW - padR}
              y2={padT + innerH}
              stroke="var(--velo-border)"
              strokeWidth="1"
            />

            <path d={totalAreaPath} fill="url(#fleetSpeedGrad)" />
            <path
              d={totalLinePath}
              fill="none"
              stroke="var(--velo-accent)"
              strokeWidth="2.2"
              strokeLinejoin="round"
            />

            {instances.length > 1 &&
              instances.map((inst) => {
                const d = chartPoints
                  .map(
                    (p, i) =>
                      `${i === 0 ? 'M' : 'L'}${xAt(i).toFixed(1)},${yAt(p.perInstance[inst.id] || 0).toFixed(1)}`,
                  )
                  .join(' ');
                return (
                  <path
                    key={inst.id}
                    d={d}
                    fill="none"
                    stroke={colorMap[inst.id]}
                    strokeWidth="1.4"
                    strokeOpacity="0.85"
                    strokeDasharray={inst.is_self ? undefined : '4 2'}
                  />
                );
              })}

            {hoverIdx !== null && hovered && (
              <g>
                <line
                  x1={xAt(hoverIdx)}
                  y1={padT}
                  x2={xAt(hoverIdx)}
                  y2={padT + innerH}
                  stroke="var(--velo-accent)"
                  strokeOpacity="0.5"
                  strokeWidth="1"
                />
                <circle
                  cx={xAt(hoverIdx)}
                  cy={yAt(hovered.totalBps)}
                  r="4"
                  fill="var(--velo-accent)"
                  stroke="var(--velo-surface)"
                  strokeWidth="2"
                />
              </g>
            )}

            <text x={padL} y={chartH - 4} fontSize="10" fill="var(--velo-muted)">
              -2m
            </text>
            <text x={chartW / 2} y={chartH - 4} textAnchor="middle" fontSize="10" fill="var(--velo-muted)">
              -1m
            </text>
            <text x={chartW - padR} y={chartH - 4} textAnchor="end" fontSize="10" fill="var(--velo-muted)">
              Now
            </text>
          </svg>

          {hoverIdx !== null && hovered && (
            <div
              className="pointer-events-none absolute top-2 right-2 px-3 py-2 text-xs velo-elevated shadow-lg backdrop-blur space-y-0.5"
              style={{ minWidth: 180 }}
            >
              <div className="font-semibold tabular-nums" style={{ color: 'var(--velo-accent)' }}>
                Combined: {formatSpeed(hovered.totalBps, speedUnit)}
              </div>
              {instances.map((inst) => (
                <div
                  key={inst.id}
                  className="flex items-center justify-between gap-3 text-[11px] tabular-nums"
                  style={{ color: 'var(--velo-muted)' }}
                >
                  <span className="flex items-center gap-1.5 truncate">
                    <span
                      className="h-1.5 w-1.5 rounded-full shrink-0"
                      style={{ backgroundColor: colorMap[inst.id] }}
                    />
                    <span className="truncate">{inst.name}</span>
                  </span>
                  <span>{formatSpeed(hovered.perInstance[inst.id] || 0, speedUnit)}</span>
                </div>
              ))}
              <div className="text-[10px] pt-0.5 opacity-65">
                {new Date(hovered.ts * 1000).toLocaleTimeString()}
              </div>
            </div>
          )}
        </div>
      </div>

      {/* Instance Cards Grid */}
      <div className="grid grid-cols-1 md:grid-cols-2 xl:grid-cols-3 gap-3.5">
        {instances.map((inst) => {
          const accent = colorMap[inst.id] || 'var(--velo-accent)';
          const diskTotal =
            inst.complete_total_bytes > 0 ? inst.complete_total_bytes : inst.incomplete_total_bytes;
          const diskFree =
            inst.complete_total_bytes > 0 ? inst.complete_free_bytes : inst.incomplete_free_bytes;
          const diskUsedPct =
            diskTotal > 0 ? Math.min(100, ((diskTotal - diskFree) / diskTotal) * 100) : 0;
          const diskLow = diskTotal > 0 && diskFree / diskTotal < 0.1;

          return (
            <div
              key={inst.id}
              className="velo-card p-4 flex flex-col justify-between gap-3 transition-colors"
              style={{
                borderColor:
                  instanceFilter === inst.id
                    ? accent
                    : !inst.online
                      ? 'rgba(244, 63, 94, 0.35)'
                      : 'var(--velo-border)',
              }}
            >
              <div className="space-y-3">
                {/* Card Top Row */}
                <div className="flex items-start justify-between gap-2">
                  <div className="min-w-0 flex-1">
                    <div className="flex items-center gap-2">
                      <span
                        className="h-2.5 w-2.5 rounded-full shrink-0"
                        style={{
                          backgroundColor: !inst.online
                            ? '#f43f5e'
                            : inst.paused
                              ? '#f59e0b'
                              : accent,
                        }}
                      />
                      <span className="font-bold text-sm truncate" title={inst.name}>
                        {inst.name}
                      </span>
                      {inst.is_self && (
                        <span
                          className="velo-badge !text-[10px] !py-0 shrink-0"
                          style={{
                            backgroundColor: 'color-mix(in srgb, var(--velo-accent) 16%, transparent)',
                            color: 'var(--velo-accent)',
                          }}
                        >
                          Host
                        </span>
                      )}
                      {inst.version && (
                        <span className="font-mono text-[10px] opacity-60 shrink-0">
                          v{inst.version}
                        </span>
                      )}
                    </div>
                    {inst.online ? (
                      <div className="mt-1 flex items-baseline gap-2">
                        <span
                          className="text-lg font-bold tabular-nums"
                          style={{ color: inst.paused ? '#f59e0b' : 'var(--velo-text)' }}
                        >
                          {inst.paused ? 'Paused' : formatSpeed(inst.speed_bps, speedUnit)}
                        </span>
                        {inst.speed_limit_kbps > 0 && (
                          <span className="text-[11px] text-amber-400 tabular-nums">
                            Cap {formatSpeed(inst.speed_limit_kbps * 1024, speedUnit)}
                          </span>
                        )}
                      </div>
                    ) : (
                      <div className="mt-1.5 text-xs text-rose-400 flex items-center gap-1.5">
                        <AlertTriangle className="h-3.5 w-3.5 shrink-0" />
                        <span className="truncate" title={inst.error || 'Offline'}>
                          {inst.error || 'Offline'}
                        </span>
                      </div>
                    )}
                  </div>

                  {inst.online && inst.update_available && (
                    <button
                      type="button"
                      onClick={() => handleInstanceUpdate(inst)}
                      className="velo-badge !text-[10px] bg-emerald-500/20 text-emerald-300 hover:bg-emerald-500/30 transition-colors cursor-pointer shrink-0 flex items-center gap-1"
                      title={`Install update v${inst.update_available} on ${inst.name}`}
                    >
                      <CircleArrowUp className="h-3 w-3" /> v{inst.update_available}
                    </button>
                  )}
                </div>

                {/* Live Metrics Strip */}
                {inst.online && (
                  <>
                    <div className="grid grid-cols-3 gap-2 text-[11px]">
                      <div className="velo-elevated px-2.5 py-1.5">
                        <div style={{ color: 'var(--velo-muted)' }}>Queue</div>
                        <div className="font-semibold tabular-nums">
                          {inst.queue_count} · {formatBytes(inst.queue_remaining_bytes)}
                        </div>
                      </div>
                      <div className="velo-elevated px-2.5 py-1.5">
                        <div style={{ color: 'var(--velo-muted)' }}>Conns</div>
                        <div className="font-semibold tabular-nums">
                          {inst.active_connections}/{inst.total_connections}
                        </div>
                      </div>
                      <div className="velo-elevated px-2.5 py-1.5">
                        <div style={{ color: 'var(--velo-muted)' }}>Today</div>
                        <div className="font-semibold tabular-nums">
                          {formatBytes(inst.day_bytes)}
                        </div>
                      </div>
                    </div>

                    {/* Storage Bar */}
                    {diskTotal > 0 && (
                      <div className="space-y-1 text-[11px]">
                        <div className="flex items-center justify-between tabular-nums">
                          <span className="flex items-center gap-1" style={{ color: 'var(--velo-muted)' }}>
                            <HardDrive className="h-3 w-3" /> Storage
                          </span>
                          <span className={diskLow ? 'text-amber-400 font-semibold' : ''}>
                            {formatBytes(diskFree)} free / {formatBytes(diskTotal)}
                          </span>
                        </div>
                        <div
                          className="h-1.5 rounded-full overflow-hidden"
                          style={{ backgroundColor: 'var(--velo-bg)' }}
                        >
                          <div
                            className="h-full rounded-full transition-all"
                            style={{
                              width: `${diskUsedPct}%`,
                              backgroundColor: diskLow ? '#f59e0b' : accent,
                            }}
                          />
                        </div>
                      </div>
                    )}
                  </>
                )}
              </div>

              {/* Card Controls Footer */}
              <div
                className="pt-2.5 border-t flex flex-wrap items-center justify-between gap-1.5 text-xs"
                style={{ borderColor: 'var(--velo-border)' }}
              >
                <div className="flex items-center gap-1.5">
                  {inst.online && (
                    <>
                      <button
                        type="button"
                        onClick={() => handleInstancePauseToggle(inst)}
                        className="velo-btn !py-1 !px-2 !text-[11px]"
                        title={inst.paused ? `Resume ${inst.name}` : `Pause ${inst.name}`}
                      >
                        {inst.paused ? (
                          <Play className="h-3 w-3 text-emerald-400" />
                        ) : (
                          <Pause className="h-3 w-3 text-amber-400" />
                        )}
                      </button>
                      <select
                        value={
                          SPEED_CAP_PRESETS.some((p) => p.kbps === inst.speed_limit_kbps)
                            ? inst.speed_limit_kbps
                            : -1
                        }
                        onChange={(e) => {
                          const v = Number(e.target.value);
                          if (v >= 0) handleInstanceSpeedCap(inst, v);
                        }}
                        className="velo-input !py-1 !px-1.5 !text-[11px]"
                        title={`Speed limit for ${inst.name}`}
                      >
                        {!SPEED_CAP_PRESETS.some((p) => p.kbps === inst.speed_limit_kbps) && (
                          <option value={-1}>
                            {Math.round(inst.speed_limit_kbps / 1024)} MB/s
                          </option>
                        )}
                        {SPEED_CAP_PRESETS.map((p) => (
                          <option key={p.kbps} value={p.kbps}>
                            {p.label}
                          </option>
                        ))}
                      </select>
                      <button
                        type="button"
                        onClick={() => onAddNzbForInstance(inst.is_self ? null : inst.id)}
                        className="velo-btn !py-1 !px-2 !text-[11px]"
                        title={`Add NZB to ${inst.name}`}
                      >
                        <Plus className="h-3 w-3" /> NZB
                      </button>
                    </>
                  )}
                </div>

                <div className="flex items-center gap-1">
                  {inst.online && (
                    <button
                      type="button"
                      onClick={() => onSelectInstance(inst.is_self ? null : inst.id, 'dashboard')}
                      className="velo-btn !py-1 !px-2.5 !text-[11px]"
                      style={{
                        borderColor: `color-mix(in srgb, ${accent} 45%, transparent)`,
                        color: accent,
                      }}
                      title={`Manage ${inst.name} right inside this tab`}
                    >
                      Manage <ArrowUpRight className="h-3 w-3" />
                    </button>
                  )}
                  {!inst.is_self && (inst.web_url || inst.url) && (
                    <a
                      href={inst.web_url || inst.url}
                      target="_blank"
                      rel="noreferrer"
                      className="velo-btn !p-1"
                      title={`Open ${inst.name} in a new browser tab`}
                    >
                      <ExternalLink className="h-3 w-3" />
                    </a>
                  )}
                </div>
              </div>
            </div>
          );
        })}

        {instances.length === 1 && (
          <div
            className="velo-card p-5 border-dashed flex flex-col items-center justify-center text-center gap-2.5"
            style={{ borderColor: 'var(--velo-border)' }}
          >
            <Network className="h-7 w-7 opacity-60" style={{ color: 'var(--velo-accent)' }} />
            <div className="font-semibold text-sm">Link Another VeloNZB Instance</div>
            <p className="text-xs max-w-xs" style={{ color: 'var(--velo-muted)' }}>
              Add your Movies, TV, Anime, or 4K containers to manage every queue, history, and self-update from this single dashboard.
            </p>
            <button
              type="button"
              onClick={onManageInstances}
              className="velo-btn velo-btn-primary !text-xs"
            >
              <Plus className="h-3.5 w-3.5" /> Add Sibling Instance
            </button>
          </div>
        )}
      </div>

      {/* Unified Live Queue across all instances */}
      <div className="velo-card overflow-hidden">
        <div
          className="px-4 py-3 border-b flex flex-wrap items-center justify-between gap-2.5"
          style={{ borderColor: 'var(--velo-border)' }}
        >
          <div className="flex flex-wrap items-center gap-2">
            <Download className="h-4 w-4" style={{ color: 'var(--velo-accent)' }} />
            <h2 className="font-semibold text-sm">Unified Queue</h2>
            <div className="flex flex-wrap items-center gap-1 ml-1">
              <button
                type="button"
                onClick={() => setInstanceFilter('all')}
                className="velo-btn !py-0.5 !px-2 !text-[11px]"
                style={
                  instanceFilter === 'all'
                    ? {
                        borderColor: 'var(--velo-accent)',
                        color: 'var(--velo-accent)',
                        backgroundColor: 'color-mix(in srgb, var(--velo-accent) 12%, transparent)',
                      }
                    : undefined
                }
              >
                All ({overview?.jobs.length ?? 0})
              </button>
              {instances.map((inst) => {
                const cnt = (overview?.jobs || []).filter((j) => j.instance_id === inst.id).length;
                const active = instanceFilter === inst.id;
                const col = colorMap[inst.id];
                return (
                  <button
                    key={inst.id}
                    type="button"
                    onClick={() => setInstanceFilter(active ? 'all' : inst.id)}
                    className="velo-btn !py-0.5 !px-2 !text-[11px]"
                    style={
                      active
                        ? {
                            borderColor: col,
                            color: col,
                            backgroundColor: `color-mix(in srgb, ${col} 14%, transparent)`,
                          }
                        : undefined
                    }
                  >
                    <span className="h-1.5 w-1.5 rounded-full" style={{ backgroundColor: col }} />
                    {inst.name} ({cnt})
                  </button>
                );
              })}
            </div>
          </div>

          <div className="relative">
            <Search
              className="h-3.5 w-3.5 absolute left-2.5 top-1/2 -translate-y-1/2"
              style={{ color: 'var(--velo-muted)' }}
            />
            <input
              type="text"
              placeholder="Filter jobs..."
              value={queueSearch}
              onChange={(e) => setQueueSearch(e.target.value)}
              className="velo-input !py-1 !pl-8 !pr-2.5 !text-xs w-48"
            />
          </div>
        </div>

        {filteredJobs.length === 0 ? (
          <div className="p-8 text-center text-xs space-y-1" style={{ color: 'var(--velo-muted)' }}>
            <div className="font-medium text-sm" style={{ color: 'var(--velo-text)' }}>
              {queueSearch || instanceFilter !== 'all'
                ? 'No matching jobs in queue'
                : 'All fleet queues are idle'}
            </div>
            <div>Active downloads and post-processing across every linked instance appear here automatically.</div>
          </div>
        ) : (
          <div className="divide-y" style={{ borderColor: 'var(--velo-border)' }}>
            {filteredJobs.map(({ instance_id, instance_name, is_self, job }) => {
              const col = colorMap[instance_id] || 'var(--velo-accent)';
              const pct = Math.max(0, Math.min(100, job.progress_percent));
              const isPaused = job.status === 'paused';
              const par2Cap = job.par2_recovery_bytes ?? 0;
              const missing = job.missing_bytes ?? 0;
              const showPar2 = missing > 0 && par2Cap > 0;
              const par2Ratio = showPar2 ? missing / par2Cap : 0;

              return (
                <div
                  key={`${instance_id}:${job.id}`}
                  className="px-4 py-3 flex flex-col gap-2 hover:bg-white/[0.02] transition-colors"
                >
                  <div className="flex items-start justify-between gap-3">
                    <div className="min-w-0 flex-1 space-y-1">
                      <div className="flex flex-wrap items-center gap-1.5">
                        <button
                          type="button"
                          onClick={() =>
                            onSelectInstance(is_self ? null : instance_id, 'queue')
                          }
                          className="velo-badge !text-[10px] !py-0 cursor-pointer shrink-0 hover:brightness-125"
                          style={{
                            backgroundColor: `color-mix(in srgb, ${col} 18%, transparent)`,
                            color: col,
                            border: `1px solid color-mix(in srgb, ${col} 35%, transparent)`,
                          }}
                          title={`Open ${instance_name}'s Queue in-tab`}
                        >
                          {instance_name}
                        </button>
                        {job.episode_tag && (
                          <span className="velo-badge !text-[10px] !py-0 font-mono bg-indigo-500/20 text-indigo-300">
                            {job.episode_tag}
                          </span>
                        )}
                        <span className="font-semibold text-sm truncate" title={job.name}>
                          {job.name}
                        </span>
                        <span
                          className="velo-badge !text-[10px] !py-0"
                          style={{ backgroundColor: 'var(--velo-elevated)', color: 'var(--velo-muted)' }}
                        >
                          {job.category}
                        </span>
                        <span className={`velo-badge !text-[10px] !py-0 capitalize ${statusColor(job.status)}`}>
                          {job.status.replace('_', ' ')}
                        </span>
                      </div>

                      <div
                        className="flex flex-wrap items-center gap-x-3 gap-y-0.5 text-[11px] tabular-nums"
                        style={{ color: 'var(--velo-muted)' }}
                      >
                        <span>
                          {formatBytes(job.downloaded_bytes)} / {formatBytes(job.total_bytes)} ({pct.toFixed(1)}%)
                        </span>
                        {job.speed_bps > 0 && (
                          <span style={{ color: 'var(--velo-accent)' }}>
                            {formatSpeed(job.speed_bps, speedUnit)}
                          </span>
                        )}
                        {job.eta_secs !== null && job.eta_secs > 0 && (
                          <span>ETA {formatDuration(job.eta_secs)}</span>
                        )}
                        {job.stage_message && (
                          <span className="text-sky-300 truncate max-w-md">{job.stage_message}</span>
                        )}
                        {showPar2 && (
                          <span
                            className={`inline-flex items-center gap-1 font-medium ${
                              par2Ratio >= 0.85
                                ? 'text-rose-400'
                                : par2Ratio >= 0.5
                                  ? 'text-amber-400'
                                  : 'text-emerald-400'
                            }`}
                          >
                            {par2Ratio >= 0.85 ? (
                              <ShieldAlert className="h-3 w-3" />
                            ) : (
                              <ShieldCheck className="h-3 w-3" />
                            )}
                            PAR2 {formatBytes(missing)} / {formatBytes(par2Cap)}
                          </span>
                        )}
                      </div>
                    </div>

                    <div className="flex items-center gap-1 shrink-0">
                      <button
                        type="button"
                        onClick={() =>
                          handleJobAction(instance_id, job.id, isPaused ? 'resume' : 'pause')
                        }
                        className="velo-btn !p-1.5"
                        title={isPaused ? 'Resume job' : 'Pause job'}
                      >
                        {isPaused ? (
                          <Play className="h-3.5 w-3.5 text-emerald-400" />
                        ) : (
                          <Pause className="h-3.5 w-3.5 text-amber-400" />
                        )}
                      </button>
                      <button
                        type="button"
                        onClick={() => {
                          if (confirm(`Remove "${job.name}" from ${instance_name}?`)) {
                            handleJobAction(instance_id, job.id, 'delete');
                          }
                        }}
                        className="velo-btn !p-1.5 hover:!text-rose-400"
                        title="Delete job & partial files"
                      >
                        <Trash2 className="h-3.5 w-3.5" />
                      </button>
                    </div>
                  </div>

                  {/* Progress bar */}
                  <div
                    className="h-1.5 rounded-full overflow-hidden"
                    style={{ backgroundColor: 'var(--velo-bg)' }}
                  >
                    <div
                      className="h-full rounded-full transition-all duration-300"
                      style={{
                        width: `${pct}%`,
                        backgroundColor: isPaused ? '#f59e0b' : col,
                      }}
                    />
                  </div>
                </div>
              );
            })}
          </div>
        )}
      </div>

      {/* Unified Recent History across all instances */}
      <div className="velo-card overflow-hidden">
        <div
          className="px-4 py-3 border-b flex flex-wrap items-center justify-between gap-2"
          style={{ borderColor: 'var(--velo-border)' }}
        >
          <div className="flex items-center gap-2">
            <HistoryIcon className="h-4 w-4" style={{ color: 'var(--velo-accent-2)' }} />
            <h2 className="font-semibold text-sm">Unified Recent History</h2>
            <span className="text-xs" style={{ color: 'var(--velo-muted)' }}>
              ({filteredHistory.length})
            </span>
          </div>
          <div className="flex items-center gap-1">
            {(['all', 'completed', 'failed'] as const).map((f) => (
              <button
                key={f}
                type="button"
                onClick={() => setHistoryFilter(f)}
                className="velo-btn !py-0.5 !px-2 !text-[11px] capitalize"
                style={
                  historyFilter === f
                    ? {
                        borderColor: 'var(--velo-accent)',
                        color: 'var(--velo-accent)',
                      }
                    : undefined
                }
              >
                {f}
              </button>
            ))}
          </div>
        </div>

        {filteredHistory.length === 0 ? (
          <div className="p-6 text-center text-xs" style={{ color: 'var(--velo-muted)' }}>
            No matching recent history items across the fleet.
          </div>
        ) : (
          <div className="divide-y" style={{ borderColor: 'var(--velo-border)' }}>
            {filteredHistory.map(({ instance_id, instance_name, is_self, record }) => {
              const col = colorMap[instance_id] || 'var(--velo-accent)';
              const ok = record.status === 'completed';
              return (
                <div
                  key={`${instance_id}:${record.id}`}
                  className="px-4 py-2.5 flex items-center justify-between gap-3 text-xs hover:bg-white/[0.02]"
                >
                  <div className="flex items-start gap-2.5 min-w-0 flex-1">
                    {ok ? (
                      <CheckCircle2 className="h-4 w-4 text-emerald-400 shrink-0 mt-0.5" />
                    ) : (
                      <XCircle className="h-4 w-4 text-rose-400 shrink-0 mt-0.5" />
                    )}
                    <div className="min-w-0 flex-1">
                      <div className="flex flex-wrap items-center gap-1.5">
                        <button
                          type="button"
                          onClick={() =>
                            onSelectInstance(is_self ? null : instance_id, 'history')
                          }
                          className="velo-badge !text-[10px] !py-0 cursor-pointer shrink-0 hover:brightness-125"
                          style={{
                            backgroundColor: `color-mix(in srgb, ${col} 18%, transparent)`,
                            color: col,
                          }}
                          title={`Open ${instance_name}'s full History in-tab`}
                        >
                          {instance_name}
                        </button>
                        <span className="font-medium truncate" title={record.name}>
                          {record.name}
                        </span>
                        <span
                          className="velo-badge !text-[10px] !py-0"
                          style={{ backgroundColor: 'var(--velo-elevated)', color: 'var(--velo-muted)' }}
                        >
                          {record.category}
                        </span>
                      </div>
                      <div
                        className="flex flex-wrap items-center gap-x-2.5 gap-y-0.5 mt-0.5 text-[11px] tabular-nums"
                        style={{ color: 'var(--velo-muted)' }}
                      >
                        <span>{formatBytes(record.total_bytes)}</span>
                        <span>avg {formatSpeed(record.avg_speed_bps, speedUnit)}</span>
                        <span>{formatRelativeTime(record.completed_at)}</span>
                        {record.error_message && (
                          <span className="text-rose-400 truncate max-w-lg" title={record.error_message}>
                            {record.error_message}
                          </span>
                        )}
                      </div>
                    </div>
                  </div>

                  <div className="flex items-center gap-1 shrink-0">
                    {!ok && (
                      <button
                        type="button"
                        onClick={() => handleHistoryAction(instance_id, record.id, 'retry')}
                        className="velo-btn !p-1.5"
                        title={`Retry on ${instance_name}`}
                      >
                        <RotateCcw className="h-3.5 w-3.5" />
                      </button>
                    )}
                    <button
                      type="button"
                      onClick={() => handleHistoryAction(instance_id, record.id, 'delete')}
                      className="velo-btn !p-1.5 hover:!text-rose-400"
                      title="Delete history entry"
                    >
                      <Trash2 className="h-3.5 w-3.5" />
                    </button>
                  </div>
                </div>
              );
            })}
          </div>
        )}
      </div>
    </div>
  );
};
