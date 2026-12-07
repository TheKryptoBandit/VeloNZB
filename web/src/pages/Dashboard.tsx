import React, { useState } from 'react';
import {
  Activity,
  ArrowRight,
  CheckCircle2,
  Cpu,
  Database,
  Download,
  Gauge,
  HardDrive,
  LayoutGrid,
  Pause,
  Play,
  Plus,
  RotateCcw,
  Server,
  Trash2,
  XCircle,
  Zap,
} from 'lucide-react';
import type {
  HistoryRecord,
  JobView,
  PageId,
  ServerRuntimeStats,
  SystemInfo,
  TelemetrySnapshot,
  UiPreferences,
} from '../api/types';
import { ThroughputChart } from '../components/ThroughputChart';
import {
  formatBytes,
  formatDuration,
  formatRelativeTime,
  formatSpeed,
  statusColor,
} from '../utils/format';

interface Props {
  telemetry: TelemetrySnapshot | null;
  telemetryHistory: TelemetrySnapshot[];
  queue: JobView[];
  recentHistory: HistoryRecord[];
  servers: ServerRuntimeStats[];
  sysInfo: SystemInfo | null;
  prefs: UiPreferences;
  onUpdatePrefs: (next: UiPreferences) => void;
  onNavigate: (page: PageId) => void;
  onOpenAdd: () => void;
  onPauseJob: (id: string) => void;
  onResumeJob: (id: string) => void;
  onDeleteJob: (id: string) => void;
  onRetryHistory: (id: string) => void;
}

const SPAN_CLASS: Record<number, string> = {
  4: 'lg:col-span-4',
  5: 'lg:col-span-5',
  6: 'lg:col-span-6',
  7: 'lg:col-span-7',
  8: 'lg:col-span-8',
  12: 'lg:col-span-12',
};

export const Dashboard: React.FC<Props> = ({
  telemetry,
  telemetryHistory,
  queue,
  recentHistory,
  servers,
  sysInfo,
  prefs,
  onUpdatePrefs,
  onNavigate,
  onOpenAdd,
  onPauseJob,
  onResumeJob,
  onDeleteJob,
  onRetryHistory,
}) => {
  const [editLayout, setEditLayout] = useState(false);
  const [dragId, setDragId] = useState<string | null>(null);

  const speed = telemetry?.speed_bps ?? 0;
  const remaining = telemetry?.queue_remaining_bytes ?? 0;
  const etaSecs = speed > 0 && remaining > 0 ? remaining / speed : null;
  const cacheUsed = telemetry?.cache_used_bytes ?? 0;
  const cacheLimit = telemetry?.cache_limit_bytes ?? 1;
  const cachePct = cacheLimit > 0 ? Math.min(100, (cacheUsed / cacheLimit) * 100) : 0;

  const moveWidget = (fromId: string, toId: string) => {
    if (fromId === toId) return;
    const list = [...prefs.widgets];
    const fromIdx = list.findIndex((w) => w.id === fromId);
    const toIdx = list.findIndex((w) => w.id === toId);
    if (fromIdx < 0 || toIdx < 0) return;
    const [moved] = list.splice(fromIdx, 1);
    list.splice(toIdx, 0, moved);
    onUpdatePrefs({ ...prefs, widgets: list });
  };

  const cycleSpan = (id: string) => {
    const order = [4, 6, 8, 12];
    const next = prefs.widgets.map((w) => {
      if (w.id !== id) return w;
      const idx = order.indexOf(w.span);
      return { ...w, span: order[(idx + 1) % order.length] };
    });
    onUpdatePrefs({ ...prefs, widgets: next });
  };

  const renderWidget = (id: string) => {
    switch (id) {
      case 'kpi-strip':
        return (
          <div className="grid grid-cols-2 md:grid-cols-4 gap-3">
            <div
              className={`velo-card p-4 flex flex-col gap-1.5 ${speed > 0 && prefs.refreshGlow ? 'velo-accent-glow' : ''}`}
            >
              <div className="flex items-center justify-between text-xs" style={{ color: 'var(--velo-muted)' }}>
                <span>Live Throughput</span>
                <Gauge className="h-4 w-4" style={{ color: 'var(--velo-accent)' }} />
              </div>
              <div className="text-2xl font-bold tabular-nums tracking-tight">
                {formatSpeed(speed, prefs.speedUnit)}
              </div>
              <div className="text-[11px] flex items-center gap-2" style={{ color: 'var(--velo-muted)' }}>
                <span className="tabular-nums">
                  {(telemetry?.articles_per_sec ?? 0).toFixed(0)} art/s
                </span>
                <span>•</span>
                <span>
                  {telemetry?.paused
                    ? 'Paused'
                    : telemetry?.speed_limit_kbps
                      ? `Cap ${formatSpeed(telemetry.speed_limit_kbps * 1024, prefs.speedUnit)}`
                      : 'Unlimited'}
                </span>
              </div>
            </div>

            <div className="velo-card p-4 flex flex-col gap-1.5">
              <div className="flex items-center justify-between text-xs" style={{ color: 'var(--velo-muted)' }}>
                <span>Queue Remaining</span>
                <Download className="h-4 w-4" style={{ color: 'var(--velo-accent-2)' }} />
              </div>
              <div className="text-2xl font-bold tabular-nums tracking-tight">
                {formatBytes(remaining)}
              </div>
              <div className="text-[11px]" style={{ color: 'var(--velo-muted)' }}>
                {queue.length} active job(s) · ETA {formatDuration(etaSecs)}
              </div>
            </div>

            <div className="velo-card p-4 flex flex-col gap-1.5">
              <div className="flex items-center justify-between text-xs" style={{ color: 'var(--velo-muted)' }}>
                <span>NNTP Connections</span>
                <Server className="h-4 w-4 text-emerald-400" />
              </div>
              <div className="text-2xl font-bold tabular-nums tracking-tight">
                {telemetry?.active_connections ?? 0}
                <span className="text-sm font-normal opacity-55">
                  {' '}
                  / {telemetry?.total_connections ?? 0}
                </span>
              </div>
              <div className="w-full h-1.5 rounded-full overflow-hidden" style={{ backgroundColor: 'var(--velo-bg)' }}>
                <div
                  className="h-full rounded-full transition-all duration-300"
                  style={{
                    width: `${
                      (telemetry?.total_connections ?? 0) > 0
                        ? Math.min(
                            100,
                            ((telemetry?.active_connections ?? 0) /
                              (telemetry?.total_connections ?? 1)) *
                              100,
                          )
                        : 0
                    }%`,
                    backgroundColor: '#10b981',
                  }}
                />
              </div>
            </div>

            <div className="velo-card p-4 flex flex-col gap-1.5">
              <div className="flex items-center justify-between text-xs" style={{ color: 'var(--velo-muted)' }}>
                <span>Host CPU & RAM</span>
                <Cpu className="h-4 w-4 text-amber-400" />
              </div>
              <div className="text-2xl font-bold tabular-nums tracking-tight">
                {(telemetry?.cpu_percent ?? 0).toFixed(1)}%
              </div>
              <div className="text-[11px] tabular-nums" style={{ color: 'var(--velo-muted)' }}>
                RSS {formatBytes(telemetry?.memory_rss_bytes ?? 0)}
                {telemetry?.active_direct_unpacks ? (
                  <span className="ml-1.5 text-cyan-400">
                    · ⚡ {telemetry.active_direct_unpacks} DU
                  </span>
                ) : null}
              </div>
            </div>
          </div>
        );

      case 'throughput-chart':
        return (
          <div className="velo-card h-full flex flex-col gap-3" style={{ padding: 'var(--velo-pad)' }}>
            <div className="flex items-center justify-between">
              <div className="flex items-center gap-2 font-semibold text-sm">
                <Activity className="h-4 w-4" style={{ color: 'var(--velo-accent)' }} />
                Real-Time Throughput
              </div>
              <span
                className="velo-badge"
                style={{
                  backgroundColor: 'var(--velo-elevated)',
                  color: 'var(--velo-accent)',
                  border: '1px solid var(--velo-border)',
                }}
              >
                {telemetry?.yenc_simd_backend || sysInfo?.yenc_simd_backend || 'SIMD Ready'}
              </span>
            </div>
            <ThroughputChart
              history={telemetryHistory}
              servers={servers}
              style={prefs.chartStyle}
              speedUnit={prefs.speedUnit}
            />
          </div>
        );

      case 'pipeline-status':
        return (
          <div className="velo-card h-full flex flex-col gap-4" style={{ padding: 'var(--velo-pad)' }}>
            <div className="flex items-center gap-2 font-semibold text-sm">
              <Zap className="h-4 w-4" style={{ color: 'var(--velo-accent)' }} />
              Cache & Pipeline Engine
            </div>

            <div className="space-y-1.5">
              <div className="flex justify-between text-xs">
                <span style={{ color: 'var(--velo-muted)' }}>Article Write Cache</span>
                <span className="tabular-nums font-medium">
                  {formatBytes(cacheUsed)} / {formatBytes(telemetry?.cache_limit_bytes ?? 0)}
                </span>
              </div>
              <div className="h-2.5 rounded-full overflow-hidden" style={{ backgroundColor: 'var(--velo-bg)' }}>
                <div
                  className="h-full rounded-full transition-all duration-300"
                  style={{
                    width: `${cachePct}%`,
                    background: 'linear-gradient(90deg, var(--velo-accent), var(--velo-accent-2))',
                  }}
                />
              </div>
              <div className="flex justify-between text-[11px]" style={{ color: 'var(--velo-muted)' }}>
                <span className="tabular-nums">{cachePct.toFixed(0)}% coalesced</span>
                <span className="tabular-nums">
                  {telemetry?.cache_flushes_total ?? 0} sequential flushes
                </span>
              </div>
            </div>

            <div className="grid grid-cols-2 gap-2.5 text-xs">
              <div className="velo-elevated p-3">
                <div style={{ color: 'var(--velo-muted)' }}>Disk Write</div>
                <div className="text-base font-semibold tabular-nums mt-0.5">
                  {formatSpeed(telemetry?.disk_write_bps ?? 0, prefs.speedUnit)}
                </div>
              </div>
              <div className="velo-elevated p-3">
                <div style={{ color: 'var(--velo-muted)' }}>Direct-Unpack</div>
                <div className="text-base font-semibold tabular-nums mt-0.5 flex items-center gap-1">
                  {telemetry?.active_direct_unpacks ?? 0}
                  <span className="text-[11px] font-normal opacity-60">active</span>
                </div>
              </div>
              <div className="velo-elevated p-3">
                <div style={{ color: 'var(--velo-muted)' }}>Post-Proc Workers</div>
                <div className="text-base font-semibold tabular-nums mt-0.5 flex items-center gap-1">
                  {telemetry?.active_postprocs ?? 0}
                  <span className="text-[11px] font-normal opacity-60">
                    {telemetry?.postproc_paused ? 'paused' : 'running'}
                  </span>
                </div>
              </div>
              <div className="velo-elevated p-3">
                <div style={{ color: 'var(--velo-muted)' }}>Engine Uptime</div>
                <div className="text-base font-semibold tabular-nums mt-0.5">
                  {formatDuration(sysInfo?.uptime_secs)}
                </div>
              </div>
            </div>
          </div>
        );

      case 'active-queue':
        return (
          <div className="velo-card h-full flex flex-col gap-3" style={{ padding: 'var(--velo-pad)' }}>
            <div className="flex items-center justify-between">
              <div className="flex items-center gap-2 font-semibold text-sm">
                <Download className="h-4 w-4" style={{ color: 'var(--velo-accent)' }} />
                Active Queue ({queue.length})
              </div>
              <div className="flex items-center gap-2">
                <button onClick={onOpenAdd} className="velo-btn !py-1 !px-2.5 !text-xs">
                  <Plus className="h-3.5 w-3.5" /> Add NZB
                </button>
                <button
                  onClick={() => onNavigate('queue')}
                  className="text-xs flex items-center gap-1 cursor-pointer hover:underline"
                  style={{ color: 'var(--velo-accent)' }}
                >
                  Open Queue <ArrowRight className="h-3 w-3" />
                </button>
              </div>
            </div>

            {queue.length === 0 ? (
              <div
                className="flex-1 flex flex-col items-center justify-center py-10 text-center rounded-xl border border-dashed"
                style={{ borderColor: 'var(--velo-border)', color: 'var(--velo-muted)' }}
              >
                <Download className="h-7 w-7 mb-2 opacity-40" />
                <div className="text-sm font-medium" style={{ color: 'var(--velo-text)' }}>
                  Queue is idle
                </div>
                <p className="text-xs mt-1">
                  Drop an `.nzb` anywhere on the window or press <kbd className="font-mono">A</kbd>{' '}
                  to start downloading.
                </p>
              </div>
            ) : (
              <div className="space-y-2.5">
                {queue.slice(0, 6).map((job) => {
                  const col = statusColor(job.status);
                  return (
                    <div key={job.id} className="velo-elevated p-3 space-y-2">
                      <div className="flex items-center justify-between gap-2">
                        <div className="min-w-0">
                          <div className="text-sm font-medium truncate">{job.name}</div>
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
                            <span>{job.category}</span>
                            <span className="tabular-nums">
                              {formatBytes(job.downloaded_bytes)} / {formatBytes(job.total_bytes)}
                            </span>
                            {job.par2_held_bytes > 0 && (
                              <span className="text-emerald-400">
                                ({formatBytes(job.par2_held_bytes)} PAR2 held)
                              </span>
                            )}
                            {job.direct_unpack_status && (
                              <span style={{ color: 'var(--velo-accent)' }}>
                                ⚡ {job.direct_unpack_status}
                              </span>
                            )}
                          </div>
                        </div>
                        <div className="flex items-center gap-1 shrink-0">
                          {job.speed_bps > 0 && (
                            <span
                              className="text-xs font-semibold tabular-nums mr-1.5"
                              style={{ color: 'var(--velo-accent)' }}
                            >
                              {formatSpeed(job.speed_bps, prefs.speedUnit)}
                            </span>
                          )}
                          {job.status === 'paused' ? (
                            <button
                              onClick={() => onResumeJob(job.id)}
                              title="Resume"
                              className="velo-btn !p-1.5"
                            >
                              <Play className="h-3.5 w-3.5" />
                            </button>
                          ) : (
                            <button
                              onClick={() => onPauseJob(job.id)}
                              title="Pause"
                              className="velo-btn !p-1.5"
                            >
                              <Pause className="h-3.5 w-3.5" />
                            </button>
                          )}
                          <button
                            onClick={() => onDeleteJob(job.id)}
                            title="Delete"
                            className="velo-btn velo-btn-danger !p-1.5"
                          >
                            <Trash2 className="h-3.5 w-3.5" />
                          </button>
                        </div>
                      </div>
                      <div className="flex items-center gap-2">
                        <div
                          className="flex-1 h-1.5 rounded-full overflow-hidden"
                          style={{ backgroundColor: 'var(--velo-bg)' }}
                        >
                          <div
                            className="h-full rounded-full transition-all duration-300"
                            style={{ width: `${job.progress_percent}%`, backgroundColor: col }}
                          />
                        </div>
                        <span className="text-[11px] tabular-nums w-11 text-right opacity-80">
                          {job.progress_percent.toFixed(0)}%
                        </span>
                      </div>
                    </div>
                  );
                })}
              </div>
            )}
          </div>
        );

      case 'server-matrix':
        return (
          <div className="velo-card h-full flex flex-col gap-3" style={{ padding: 'var(--velo-pad)' }}>
            <div className="flex items-center justify-between">
              <div className="flex items-center gap-2 font-semibold text-sm">
                <Server className="h-4 w-4" style={{ color: 'var(--velo-accent)' }} />
                Server Routing Matrix
              </div>
              <button
                onClick={() => onNavigate('servers')}
                className="text-xs flex items-center gap-1 cursor-pointer hover:underline"
                style={{ color: 'var(--velo-accent)' }}
              >
                Manage <ArrowRight className="h-3 w-3" />
              </button>
            </div>

            {servers.length === 0 ? (
              <div
                className="flex-1 flex flex-col items-center justify-center py-8 text-center rounded-xl border border-dashed"
                style={{ borderColor: 'var(--velo-border)', color: 'var(--velo-muted)' }}
              >
                <Server className="h-6 w-6 mb-2 opacity-40" />
                <div className="text-xs">No Usenet servers configured yet.</div>
                <button
                  onClick={() => onNavigate('servers')}
                  className="velo-btn velo-btn-primary !text-xs mt-3"
                >
                  Add First Server
                </button>
              </div>
            ) : (
              <div className="space-y-2">
                {servers.map((s) => {
                  const healthCol = !s.enabled
                    ? '#64748b'
                    : s.circuit_open
                      ? '#ef4444'
                      : s.health_score >= 85
                        ? '#10b981'
                        : '#f59e0b';
                  return (
                    <div key={s.id} className="velo-elevated p-2.5 text-xs space-y-1.5">
                      <div className="flex items-center justify-between gap-2">
                        <div className="flex items-center gap-2 min-w-0">
                          <span
                            className="h-2 w-2 rounded-full shrink-0"
                            style={{ backgroundColor: healthCol }}
                          />
                          <span className="font-medium truncate">{s.name}</span>
                          <span
                            className="velo-badge !text-[10px] !py-0"
                            style={{
                              backgroundColor: 'var(--velo-bg)',
                              color: s.backup ? '#f59e0b' : 'var(--velo-accent)',
                            }}
                          >
                            {s.backup ? 'FILL' : `P${s.priority}`}
                          </span>
                        </div>
                        <span className="tabular-nums font-semibold" style={{ color: 'var(--velo-accent)' }}>
                          {formatSpeed(s.current_bps, prefs.speedUnit)}
                        </span>
                      </div>
                      <div
                        className="flex items-center justify-between text-[11px] tabular-nums"
                        style={{ color: 'var(--velo-muted)' }}
                      >
                        <span>
                          {s.active_connections}/{s.max_connections} conns · pipe {s.pipeline_depth}x
                        </span>
                        <span>
                          {s.circuit_open
                            ? `Retry ${s.circuit_retry_in_secs ?? 0}s`
                            : `${s.ewma_latency_ms.toFixed(0)} ms`}
                        </span>
                      </div>
                    </div>
                  );
                })}
              </div>
            )}
          </div>
        );

      case 'recent-history':
        return (
          <div className="velo-card h-full flex flex-col gap-3" style={{ padding: 'var(--velo-pad)' }}>
            <div className="flex items-center justify-between">
              <div className="flex items-center gap-2 font-semibold text-sm">
                <Database className="h-4 w-4" style={{ color: 'var(--velo-accent)' }} />
                Recent Completions
              </div>
              <button
                onClick={() => onNavigate('history')}
                className="text-xs flex items-center gap-1 cursor-pointer hover:underline"
                style={{ color: 'var(--velo-accent)' }}
              >
                All History <ArrowRight className="h-3 w-3" />
              </button>
            </div>
            {recentHistory.length === 0 ? (
              <div className="py-8 text-center text-xs" style={{ color: 'var(--velo-muted)' }}>
                Completed and failed jobs will appear here with stage timings.
              </div>
            ) : (
              <div className="divide-y" style={{ borderColor: 'var(--velo-border)' }}>
                {recentHistory.slice(0, 6).map((h) => (
                  <div
                    key={h.id}
                    className="flex items-center justify-between gap-3 py-2 text-xs"
                    style={{ borderColor: 'var(--velo-border)' }}
                  >
                    <div className="flex items-center gap-2 min-w-0">
                      {h.status === 'completed' ? (
                        <CheckCircle2 className="h-4 w-4 text-emerald-400 shrink-0" />
                      ) : (
                        <XCircle className="h-4 w-4 text-rose-400 shrink-0" />
                      )}
                      <div className="min-w-0">
                        <div className="font-medium truncate">{h.name}</div>
                        <div className="text-[11px] flex items-center gap-2" style={{ color: 'var(--velo-muted)' }}>
                          <span>{h.category}</span>
                          <span>{formatBytes(h.total_bytes)}</span>
                          <span>{formatRelativeTime(h.completed_at)}</span>
                          {h.direct_unpacked && <span className="text-cyan-400">⚡ DU</span>}
                          {h.par2_repaired && <span className="text-amber-400">PAR2</span>}
                        </div>
                      </div>
                    </div>
                    {h.status === 'failed' && h.nzb_backup_path && (
                      <button
                        onClick={() => onRetryHistory(h.id)}
                        className="velo-btn !py-1 !px-2 !text-[11px] shrink-0"
                      >
                        <RotateCcw className="h-3 w-3" /> Retry
                      </button>
                    )}
                  </div>
                ))}
              </div>
            )}
          </div>
        );

      case 'storage-gauges': {
        const incFree = telemetry?.incomplete_free_bytes ?? 0;
        const incTot = telemetry?.incomplete_total_bytes ?? 0;
        const incUsedPct = incTot > 0 ? ((incTot - incFree) / incTot) * 100 : 0;
        const cmpFree = telemetry?.complete_free_bytes ?? 0;
        const cmpTot = telemetry?.complete_total_bytes ?? 0;
        const cmpUsedPct = cmpTot > 0 ? ((cmpTot - cmpFree) / cmpTot) * 100 : 0;
        return (
          <div className="velo-card h-full flex flex-col gap-4" style={{ padding: 'var(--velo-pad)' }}>
            <div className="flex items-center gap-2 font-semibold text-sm">
              <HardDrive className="h-4 w-4" style={{ color: 'var(--velo-accent)' }} />
              Storage & Transfer Totals
            </div>
            <div className="space-y-3 text-xs">
              <div>
                <div className="flex justify-between mb-1">
                  <span style={{ color: 'var(--velo-muted)' }}>Incomplete Volume</span>
                  <span className="tabular-nums font-medium">{formatBytes(incFree)} free</span>
                </div>
                <div className="h-2 rounded-full overflow-hidden" style={{ backgroundColor: 'var(--velo-bg)' }}>
                  <div
                    className="h-full rounded-full"
                    style={{
                      width: `${Math.min(100, incUsedPct)}%`,
                      backgroundColor: incUsedPct > 90 ? '#ef4444' : 'var(--velo-accent)',
                    }}
                  />
                </div>
              </div>
              <div>
                <div className="flex justify-between mb-1">
                  <span style={{ color: 'var(--velo-muted)' }}>Complete Volume</span>
                  <span className="tabular-nums font-medium">{formatBytes(cmpFree)} free</span>
                </div>
                <div className="h-2 rounded-full overflow-hidden" style={{ backgroundColor: 'var(--velo-bg)' }}>
                  <div
                    className="h-full rounded-full"
                    style={{
                      width: `${Math.min(100, cmpUsedPct)}%`,
                      backgroundColor: cmpUsedPct > 90 ? '#ef4444' : 'var(--velo-accent-2)',
                    }}
                  />
                </div>
              </div>
            </div>
            <div className="grid grid-cols-2 gap-2 text-xs pt-1">
              {[
                ['Today', sysInfo?.totals.day_bytes ?? 0],
                ['7 Days', sysInfo?.totals.week_bytes ?? 0],
                ['This Month', sysInfo?.totals.month_bytes ?? 0],
                ['All Time', sysInfo?.totals.all_time_bytes ?? 0],
              ].map(([lbl, val]) => (
                <div key={lbl as string} className="velo-elevated px-3 py-2 flex justify-between items-center">
                  <span style={{ color: 'var(--velo-muted)' }}>{lbl as string}</span>
                  <strong className="tabular-nums">{formatBytes(val as number)}</strong>
                </div>
              ))}
            </div>
          </div>
        );
      }

      default:
        return null;
    }
  };

  const visibleWidgets = prefs.widgets.filter((w) => w.visible);

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div>
          <h1 className="text-xl font-bold tracking-tight">Command Dashboard</h1>
          <p className="text-xs" style={{ color: 'var(--velo-muted)' }}>
            Live SIMD yEnc telemetry, smart multi-server routing, and Direct-Unpack pipeline
          </p>
        </div>
        <div className="flex items-center gap-2">
          <button
            onClick={() => setEditLayout((v) => !v)}
            className="velo-btn !text-xs"
            style={
              editLayout
                ? { borderColor: 'var(--velo-accent)', color: 'var(--velo-accent)' }
                : undefined
            }
          >
            <LayoutGrid className="h-3.5 w-3.5" />
            {editLayout ? 'Done Arranging' : 'Arrange Widgets'}
          </button>
          <button onClick={() => onNavigate('customize')} className="velo-btn !text-xs">
            Theme Studio
          </button>
        </div>
      </div>

      {editLayout && (
        <div
          className="velo-elevated px-4 py-2.5 text-xs flex flex-wrap items-center justify-between gap-2"
          style={{ borderColor: 'var(--velo-accent)' }}
        >
          <span>
            Drag widget cards to reorder them, click <strong>Resize</strong> to change column width,
            or toggle visibility inside Theme Studio.
          </span>
        </div>
      )}

      <div className="grid grid-cols-1 lg:grid-cols-12 gap-4">
        {visibleWidgets.map((w) => (
          <div
            key={w.id}
            draggable={editLayout}
            onDragStart={() => setDragId(w.id)}
            onDragOver={(e) => {
              if (editLayout) e.preventDefault();
            }}
            onDrop={() => {
              if (editLayout && dragId) {
                moveWidget(dragId, w.id);
                setDragId(null);
              }
            }}
            className={`col-span-1 ${SPAN_CLASS[w.span] || 'lg:col-span-12'} relative ${
              editLayout ? 'cursor-grab ring-1 ring-dashed ring-cyan-400/50 rounded-xl' : ''
            }`}
          >
            {editLayout && (
              <div className="absolute -top-2.5 right-3 z-10 flex items-center gap-1">
                <button
                  onClick={() => cycleSpan(w.id)}
                  className="velo-btn !py-0.5 !px-2 !text-[10px] shadow"
                >
                  Width: {w.span}/12
                </button>
              </div>
            )}
            {renderWidget(w.id)}
          </div>
        ))}
      </div>
    </div>
  );
};
