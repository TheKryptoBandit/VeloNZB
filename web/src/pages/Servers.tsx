import React, { useEffect, useState } from 'react';
import {
  Activity,
  BarChart3,
  CheckCircle2,
  Edit3,
  Lock,
  Plus,
  RefreshCw,
  Server,
  ShieldAlert,
  Trash2,
  X,
  Zap,
} from 'lucide-react';
import { api } from '../api/client';
import type {
  ServerAnalyticsResponse,
  ServerConfig,
  ServerRuntimeStats,
  ServerTestResult,
  UiPreferences,
} from '../api/types';
import { formatBytes, formatSpeed } from '../utils/format';

const ANALYTICS_COLORS = ['#22d3ee', '#818cf8', '#10b981', '#f59e0b', '#f43f5e', '#38bdf8'];

interface Props {
  liveStats: ServerRuntimeStats[];
  speedUnit: UiPreferences['speedUnit'];
  onToast: (kind: 'success' | 'error' | 'info', msg: string) => void;
}

const EMPTY_SERVER: ServerConfig = {
  id: '',
  name: '',
  host: '',
  port: 563,
  username: '',
  password: '',
  tls: true,
  verify_tls: true,
  connections: 25,
  priority: 0,
  backup: false,
  optional: false,
  retention_days: 0,
  pipeline_depth: 4,
  timeout_secs: 30,
  enabled: true,
  quota_gb_monthly: 0,
  notes: '',
};

export const Servers: React.FC<Props> = ({ liveStats, speedUnit, onToast }) => {
  const [configs, setConfigs] = useState<ServerConfig[]>([]);
  const [editing, setEditing] = useState<ServerConfig | null>(null);
  const [isNew, setIsNew] = useState(false);
  const [testing, setTesting] = useState(false);
  const [testResult, setTestResult] = useState<ServerTestResult | null>(null);
  const [analyticsDays, setAnalyticsDays] = useState<7 | 14 | 30>(14);
  const [analytics, setAnalytics] = useState<ServerAnalyticsResponse | null>(null);
  const [hoverDayIdx, setHoverDayIdx] = useState<number | null>(null);

  const load = async () => {
    try {
      const [res, an] = await Promise.all([
        api.getServers(),
        api.getServerAnalytics(analyticsDays),
      ]);
      setConfigs(res.configs);
      setAnalytics(an);
    } catch (e) {
      onToast('error', e instanceof Error ? e.message : 'Failed loading servers');
    }
  };

  useEffect(() => {
    load();
  }, [analyticsDays]);

  const statById = new Map(liveStats.map((s) => [s.id, s]));

  const saveServer = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!editing) return;
    try {
      if (isNew) {
        await api.createServer(editing);
        onToast('success', `Added server "${editing.name}"`);
      } else {
        await api.updateServer(editing.id, editing);
        onToast('success', `Updated server "${editing.name}"`);
      }
      setEditing(null);
      setTestResult(null);
      load();
    } catch (err) {
      onToast('error', err instanceof Error ? err.message : 'Save failed');
    }
  };

  const runTest = async (srv: ServerConfig) => {
    setTesting(true);
    setTestResult(null);
    try {
      const res = await api.testServer(srv);
      setTestResult(res);
    } catch (err) {
      onToast('error', err instanceof Error ? err.message : 'Test failed');
    } finally {
      setTesting(false);
    }
  };

  const toggleEnabled = async (srv: ServerConfig) => {
    await api.updateServer(srv.id, { ...srv, enabled: !srv.enabled });
    load();
  };

  const primaries = configs.filter((c) => !c.backup).sort((a, b) => a.priority - b.priority);
  const backups = configs.filter((c) => c.backup).sort((a, b) => a.priority - b.priority);

  const renderCard = (srv: ServerConfig) => {
    const st = statById.get(srv.id);
    const quotaBytes = srv.quota_gb_monthly * 1024 * 1024 * 1024;
    const quotaPct =
      quotaBytes > 0 && st ? Math.min(100, (st.bytes_month / quotaBytes) * 100) : 0;

    return (
      <div
        key={srv.id}
        className={`velo-card p-4 space-y-3 ${!srv.enabled ? 'opacity-60' : ''}`}
      >
        <div className="flex items-start justify-between gap-2">
          <div className="min-w-0">
            <div className="flex items-center gap-2">
              <span
                className="h-2.5 w-2.5 rounded-full shrink-0"
                style={{
                  backgroundColor: !srv.enabled
                    ? '#64748b'
                    : st?.circuit_open
                      ? '#ef4444'
                      : '#10b981',
                }}
              />
              <h3 className="font-semibold text-base truncate">{srv.name}</h3>
              <span
                className="velo-badge"
                style={{
                  backgroundColor: srv.backup ? 'rgba(245,158,11,0.16)' : 'var(--velo-elevated)',
                  color: srv.backup ? '#fbbf24' : 'var(--velo-accent)',
                }}
              >
                {srv.backup ? `Fill · P${srv.priority}` : `Tier P${srv.priority}`}
              </span>
              {srv.tls && <Lock className="h-3.5 w-3.5 text-emerald-400" />}
            </div>
            <div className="text-xs font-mono mt-0.5 opacity-70">
              {srv.host}:{srv.port} · {srv.username || 'anonymous'}
            </div>
          </div>

          <div className="flex items-center gap-1.5">
            {st?.circuit_open && (
              <button
                onClick={async () => {
                  await api.resetServerCircuit(srv.id);
                  onToast('info', `Reset circuit breaker for "${srv.name}"`);
                }}
                className="velo-btn !py-1 !px-2 !text-xs text-amber-400"
              >
                <RefreshCw className="h-3 w-3" /> Reset Circuit
              </button>
            )}
            <button
              onClick={() => toggleEnabled(srv)}
              className="velo-btn !py-1 !px-2.5 !text-xs"
            >
              {srv.enabled ? 'Disable' : 'Enable'}
            </button>
            <button
              onClick={() => {
                setEditing({ ...srv });
                setIsNew(false);
                setTestResult(null);
              }}
              className="velo-btn !p-1.5"
            >
              <Edit3 className="h-3.5 w-3.5" />
            </button>
            <button
              onClick={async () => {
                if (!confirm(`Delete server "${srv.name}"?`)) return;
                await api.deleteServer(srv.id);
                onToast('info', `Deleted "${srv.name}"`);
                load();
              }}
              className="velo-btn velo-btn-danger !p-1.5"
            >
              <Trash2 className="h-3.5 w-3.5" />
            </button>
          </div>
        </div>

        <div className="grid grid-cols-2 sm:grid-cols-5 gap-2 text-xs">
          <div className="velo-elevated p-2.5">
            <div style={{ color: 'var(--velo-muted)' }}>Speed</div>
            <div className="font-semibold tabular-nums mt-0.5" style={{ color: 'var(--velo-accent)' }}>
              {formatSpeed(st?.current_bps ?? 0, speedUnit)}
            </div>
          </div>
          <div className="velo-elevated p-2.5">
            <div style={{ color: 'var(--velo-muted)' }}>Connections</div>
            <div className="font-semibold tabular-nums mt-0.5">
              {st?.active_connections ?? 0} / {srv.connections}
            </div>
          </div>
          <div className="velo-elevated p-2.5">
            <div style={{ color: 'var(--velo-muted)' }}>Latency (EWMA)</div>
            <div className="font-semibold tabular-nums mt-0.5">
              {(st?.ewma_latency_ms ?? 0).toFixed(1)} ms
            </div>
          </div>
          <div className="velo-elevated p-2.5">
            <div style={{ color: 'var(--velo-muted)' }}>Pipeline / Ret.</div>
            <div className="font-semibold tabular-nums mt-0.5">
              {srv.pipeline_depth}x · {srv.retention_days > 0 ? `${srv.retention_days}d` : '∞'}
            </div>
          </div>
          <div className="velo-elevated p-2.5">
            <div style={{ color: 'var(--velo-muted)' }}>Month / OK</div>
            <div className="font-semibold tabular-nums mt-0.5">
              {formatBytes(st?.bytes_month ?? 0)}
            </div>
          </div>
        </div>

        {srv.quota_gb_monthly > 0 && (
          <div className="space-y-1 text-[11px]">
            <div className="flex justify-between" style={{ color: 'var(--velo-muted)' }}>
              <span>Monthly Quota</span>
              <span className="tabular-nums">
                {formatBytes(st?.bytes_month ?? 0)} / {srv.quota_gb_monthly} GiB ({quotaPct.toFixed(1)}%)
              </span>
            </div>
            <div className="h-1.5 rounded-full overflow-hidden" style={{ backgroundColor: 'var(--velo-bg)' }}>
              <div
                className="h-full rounded-full"
                style={{
                  width: `${quotaPct}%`,
                  backgroundColor: quotaPct > 90 ? '#ef4444' : 'var(--velo-accent)',
                }}
              />
            </div>
          </div>
        )}

        {st?.last_error && (
          <div className="flex items-center gap-2 text-xs text-rose-400 bg-rose-500/10 border border-rose-500/20 rounded-lg px-3 py-1.5">
            <ShieldAlert className="h-3.5 w-3.5 shrink-0" />
            <span className="truncate">{st.last_error}</span>
          </div>
        )}
      </div>
    );
  };

  return (
    <div className="space-y-5">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h1 className="text-xl font-bold tracking-tight">Usenet Servers & Routing</h1>
          <p className="text-xs" style={{ color: 'var(--velo-muted)' }}>
            Priority tiers, retention-aware routing, EWMA latency scoring, NNTP pipelining, and backup fill pools
          </p>
        </div>
        <button
          onClick={() => {
            setEditing({ ...EMPTY_SERVER });
            setIsNew(true);
            setTestResult(null);
          }}
          className="velo-btn velo-btn-primary"
        >
          <Plus className="h-4 w-4" /> Add Server
        </button>
      </div>

      {configs.length === 0 ? (
        <div className="velo-card py-16 text-center space-y-3">
          <Server className="h-10 w-10 mx-auto opacity-35" />
          <div className="font-semibold">No NNTP servers configured</div>
          <p className="text-xs max-w-md mx-auto" style={{ color: 'var(--velo-muted)' }}>
            Add your primary unlimited provider and optional block/fill backup accounts. VeloNZB
            automatically pipelines BODY commands and routes around missing articles or expired
            retention.
          </p>
          <button
            onClick={() => {
              setEditing({ ...EMPTY_SERVER });
              setIsNew(true);
            }}
            className="velo-btn velo-btn-primary"
          >
            <Plus className="h-4 w-4" /> Configure First Server
          </button>
        </div>
      ) : (
        <>
          {primaries.length > 0 && (
            <div className="space-y-2.5">
              <div className="text-xs font-semibold uppercase tracking-wider flex items-center gap-2" style={{ color: 'var(--velo-muted)' }}>
                <Zap className="h-3.5 w-3.5" style={{ color: 'var(--velo-accent)' }} />
                Primary Pool ({primaries.length})
              </div>
              <div className="space-y-3">{primaries.map(renderCard)}</div>
            </div>
          )}

          {backups.length > 0 && (
            <div className="space-y-2.5">
              <div className="text-xs font-semibold uppercase tracking-wider flex items-center gap-2" style={{ color: 'var(--velo-muted)' }}>
                <Activity className="h-3.5 w-3.5 text-amber-400" />
                Backup / Block Fill Pool ({backups.length})
              </div>
              <div className="space-y-3">{backups.map(renderCard)}</div>
            </div>
          )}

          {/* Historical Usage, Latency, Completion & Quota Burn-Rate Analytics */}
          {analytics && analytics.servers.length > 0 && (() => {
            const dates = analytics.dates;
            const dayTotals = dates.map((_, di) =>
              analytics.servers.reduce((acc, s) => acc + (s.daily[di]?.bytes || 0), 0),
            );
            const maxDay = Math.max(...dayTotals, 1024 * 1024);
            const chartW = 720;
            const chartH = 150;
            const slotW = dates.length > 0 ? chartW / dates.length : chartW;
            const barW = Math.max(4, slotW * 0.68);
            const hovDate = hoverDayIdx !== null ? dates[hoverDayIdx] : null;

            return (
              <div className="velo-card p-4 space-y-4 text-xs">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div className="flex items-center gap-2 font-semibold text-sm">
                    <BarChart3 className="h-4 w-4" style={{ color: 'var(--velo-accent)' }} />
                    Historical Usage, Latency & Burn-Rate ETA
                  </div>
                  <div className="flex items-center gap-1.5">
                    {([7, 14, 30] as const).map((d) => (
                      <button
                        key={d}
                        onClick={() => setAnalyticsDays(d)}
                        className="velo-btn !py-1 !px-2 !text-xs"
                        style={
                          analyticsDays === d
                            ? { borderColor: 'var(--velo-accent)', color: 'var(--velo-accent)' }
                            : undefined
                        }
                      >
                        {d}d
                      </button>
                    ))}
                  </div>
                </div>

                <div className="relative">
                  <svg
                    viewBox={`0 0 ${chartW} ${chartH + 20}`}
                    className="w-full select-none"
                    style={{ height: 170 }}
                    onMouseLeave={() => setHoverDayIdx(null)}
                  >
                    {[0.5, 1].map((frac) => {
                      const y = chartH * (1 - frac) + 4;
                      return (
                        <g key={frac}>
                          <line
                            x1={0}
                            y1={y}
                            x2={chartW}
                            y2={y}
                            stroke="var(--velo-border)"
                            strokeDasharray="3 4"
                          />
                          <text x={2} y={y + 11} fontSize="9" fill="var(--velo-muted)" opacity="0.7">
                            {formatBytes(maxDay * frac, 0)}
                          </text>
                        </g>
                      );
                    })}
                    <line x1={0} y1={chartH} x2={chartW} y2={chartH} stroke="var(--velo-border)" />
                    {dates.map((day, di) => {
                      let yBottom = chartH;
                      const x = di * slotW + (slotW - barW) / 2;
                      return (
                        <g key={day} onMouseEnter={() => setHoverDayIdx(di)}>
                          <rect
                            x={di * slotW}
                            y={0}
                            width={slotW}
                            height={chartH}
                            fill={hoverDayIdx === di ? 'rgba(255,255,255,0.04)' : 'transparent'}
                          />
                          {analytics.servers.map((srv, si) => {
                            const b = srv.daily[di]?.bytes || 0;
                            if (b <= 0) return null;
                            const h = Math.max(1.5, (b / maxDay) * (chartH - 8));
                            yBottom -= h;
                            return (
                              <rect
                                key={srv.server_id}
                                x={x}
                                y={yBottom}
                                width={barW}
                                height={h}
                                rx="2"
                                fill={ANALYTICS_COLORS[si % ANALYTICS_COLORS.length]}
                                opacity={hoverDayIdx === null || hoverDayIdx === di ? 0.88 : 0.45}
                              />
                            );
                          })}
                          {(di === 0 || di === dates.length - 1 || di === Math.floor(dates.length / 2)) && (
                            <text
                              x={di * slotW + slotW / 2}
                              y={chartH + 14}
                              textAnchor={di === 0 ? 'start' : di === dates.length - 1 ? 'end' : 'middle'}
                              fontSize="9"
                              fill="var(--velo-muted)"
                            >
                              {day.slice(5)}
                            </text>
                          )}
                        </g>
                      );
                    })}
                  </svg>
                  {hoverDayIdx !== null && hovDate && (
                    <div className="pointer-events-none absolute top-1 right-1 velo-elevated px-3 py-2 text-[11px] shadow-lg space-y-0.5">
                      <div className="font-semibold">{hovDate}</div>
                      {analytics.servers.map((s, si) => {
                        const row = s.daily[hoverDayIdx];
                        return (
                          <div key={s.server_id} className="flex items-center justify-between gap-3 tabular-nums">
                            <span className="flex items-center gap-1">
                              <span
                                className="h-2 w-2 rounded-full"
                                style={{ backgroundColor: ANALYTICS_COLORS[si % ANALYTICS_COLORS.length] }}
                              />
                              {s.server_name}
                            </span>
                            <span>
                              {formatBytes(row?.bytes || 0)} · {(row?.completion_percent ?? 100).toFixed(0)}%
                            </span>
                          </div>
                        );
                      })}
                    </div>
                  )}
                </div>

                <div className="grid grid-cols-1 md:grid-cols-2 lg:grid-cols-3 gap-2.5">
                  {analytics.servers.map((s, si) => (
                    <div key={s.server_id} className="velo-elevated p-3 space-y-1.5">
                      <div className="flex items-center justify-between gap-2">
                        <span className="font-semibold flex items-center gap-1.5 truncate">
                          <span
                            className="h-2.5 w-2.5 rounded-full shrink-0"
                            style={{ backgroundColor: ANALYTICS_COLORS[si % ANALYTICS_COLORS.length] }}
                          />
                          {s.server_name}
                        </span>
                        <span className="tabular-nums text-[11px]" style={{ color: 'var(--velo-muted)' }}>
                          {s.completion_percent.toFixed(1)}% ok · {s.avg_latency_ms.toFixed(0)} ms
                        </span>
                      </div>
                      <div className="grid grid-cols-3 gap-1.5 text-[11px] tabular-nums">
                        <div>
                          <div className="opacity-60">{analytics.days}d Vol</div>
                          <strong>{formatBytes(s.bytes_period)}</strong>
                        </div>
                        <div>
                          <div className="opacity-60">Burn/day</div>
                          <strong>{formatBytes(s.avg_bytes_per_day)}</strong>
                        </div>
                        <div>
                          <div className="opacity-60">Proj 30d</div>
                          <strong>{formatBytes(s.projected_month_bytes)}</strong>
                        </div>
                      </div>
                      {s.quota_gb_monthly > 0 && (
                        <div
                          className="text-[11px] pt-1 border-t flex justify-between tabular-nums"
                          style={{ borderColor: 'var(--velo-border)' }}
                        >
                          <span className="opacity-70">
                            Left: {formatBytes(s.quota_remaining_bytes ?? 0)}
                          </span>
                          <span
                            style={{
                              color:
                                s.quota_eta_days !== null && s.quota_eta_days < 7
                                  ? '#f87171'
                                  : 'var(--velo-accent)',
                            }}
                          >
                            {s.quota_eta_days === null
                              ? 'ETA: ∞'
                              : s.quota_eta_days === 0
                                ? 'Quota exhausted'
                                : `ETA: ${s.quota_eta_days.toFixed(1)}d`}
                          </span>
                        </div>
                      )}
                    </div>
                  ))}
                </div>
              </div>
            );
          })()}
        </>
      )}

      {editing && (
        <div
          className="fixed inset-0 z-50 flex items-center justify-center p-4"
          style={{ backgroundColor: 'rgba(2,6,15,0.72)', backdropFilter: 'blur(5px)' }}
          onClick={() => setEditing(null)}
        >
          <form
            onSubmit={saveServer}
            onClick={(e) => e.stopPropagation()}
            className="velo-card w-full max-w-xl p-5 space-y-3.5 text-xs max-h-[92vh] overflow-y-auto"
          >
            <div className="flex items-center justify-between">
              <h3 className="text-base font-semibold">
                {isNew ? 'Add Usenet Server' : `Edit ${editing.name}`}
              </h3>
              <button type="button" onClick={() => setEditing(null)} className="velo-btn !p-1">
                <X className="h-4 w-4" />
              </button>
            </div>

            <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
              <label className="flex flex-col gap-1">
                <span style={{ color: 'var(--velo-muted)' }}>Display Name</span>
                <input
                  required
                  placeholder="Eweka EU"
                  className="velo-input"
                  value={editing.name}
                  onChange={(e) => setEditing({ ...editing, name: e.target.value })}
                />
              </label>
              <label className="flex flex-col gap-1">
                <span style={{ color: 'var(--velo-muted)' }}>Hostname</span>
                <input
                  required
                  placeholder="news.provider.com"
                  className="velo-input"
                  value={editing.host}
                  onChange={(e) => setEditing({ ...editing, host: e.target.value })}
                />
              </label>
              <label className="flex flex-col gap-1">
                <span style={{ color: 'var(--velo-muted)' }}>Port</span>
                <input
                  type="number"
                  required
                  className="velo-input"
                  value={editing.port}
                  onChange={(e) => setEditing({ ...editing, port: Number(e.target.value) })}
                />
              </label>
              <label className="flex flex-col gap-1">
                <span style={{ color: 'var(--velo-muted)' }}>Max Connections</span>
                <input
                  type="number"
                  min={1}
                  max={200}
                  className="velo-input"
                  value={editing.connections}
                  onChange={(e) => setEditing({ ...editing, connections: Number(e.target.value) })}
                />
              </label>
              <label className="flex flex-col gap-1">
                <span style={{ color: 'var(--velo-muted)' }}>Username</span>
                <input
                  className="velo-input"
                  value={editing.username}
                  onChange={(e) => setEditing({ ...editing, username: e.target.value })}
                />
              </label>
              <label className="flex flex-col gap-1">
                <span style={{ color: 'var(--velo-muted)' }}>Password</span>
                <input
                  type="password"
                  className="velo-input"
                  value={editing.password}
                  onChange={(e) => setEditing({ ...editing, password: e.target.value })}
                />
              </label>
              <label className="flex flex-col gap-1">
                <span style={{ color: 'var(--velo-muted)' }}>Priority (0 = highest)</span>
                <input
                  type="number"
                  min={0}
                  max={99}
                  className="velo-input"
                  value={editing.priority}
                  onChange={(e) => setEditing({ ...editing, priority: Number(e.target.value) })}
                />
              </label>
              <label className="flex flex-col gap-1">
                <span style={{ color: 'var(--velo-muted)' }}>Retention Days (0 = unlimited)</span>
                <input
                  type="number"
                  min={0}
                  className="velo-input"
                  value={editing.retention_days}
                  onChange={(e) =>
                    setEditing({ ...editing, retention_days: Number(e.target.value) })
                  }
                />
              </label>
              <label className="flex flex-col gap-1">
                <span style={{ color: 'var(--velo-muted)' }}>
                  NNTP Pipeline Depth: <strong>{editing.pipeline_depth}x</strong>
                </span>
                <input
                  type="range"
                  min={1}
                  max={16}
                  value={editing.pipeline_depth}
                  onChange={(e) =>
                    setEditing({ ...editing, pipeline_depth: Number(e.target.value) })
                  }
                />
              </label>
              <label className="flex flex-col gap-1">
                <span style={{ color: 'var(--velo-muted)' }}>Monthly Quota GiB (0 = none)</span>
                <input
                  type="number"
                  min={0}
                  className="velo-input"
                  value={editing.quota_gb_monthly}
                  onChange={(e) =>
                    setEditing({ ...editing, quota_gb_monthly: Number(e.target.value) })
                  }
                />
              </label>
            </div>

            <div className="flex flex-wrap gap-5 pt-1">
              <label className="flex items-center gap-1.5 cursor-pointer">
                <input
                  type="checkbox"
                  checked={editing.tls}
                  onChange={(e) =>
                    setEditing({
                      ...editing,
                      tls: e.target.checked,
                      port: e.target.checked && editing.port === 119 ? 563 : !e.target.checked && editing.port === 563 ? 119 : editing.port,
                    })
                  }
                />
                SSL / TLS
              </label>
              <label className="flex items-center gap-1.5 cursor-pointer">
                <input
                  type="checkbox"
                  checked={editing.verify_tls}
                  onChange={(e) => setEditing({ ...editing, verify_tls: e.target.checked })}
                />
                Verify TLS Cert
              </label>
              <label className="flex items-center gap-1.5 cursor-pointer">
                <input
                  type="checkbox"
                  checked={editing.backup}
                  onChange={(e) => setEditing({ ...editing, backup: e.target.checked })}
                />
                Backup / Fill Account
              </label>
              <label className="flex items-center gap-1.5 cursor-pointer">
                <input
                  type="checkbox"
                  checked={editing.enabled}
                  onChange={(e) => setEditing({ ...editing, enabled: e.target.checked })}
                />
                Enabled
              </label>
            </div>

            {testResult && (
              <div
                className={`p-3 rounded-lg border text-xs ${
                  testResult.ok
                    ? 'bg-emerald-500/10 border-emerald-500/30 text-emerald-300'
                    : 'bg-rose-500/10 border-rose-500/30 text-rose-300'
                }`}
              >
                <div className="flex items-center gap-1.5 font-semibold">
                  {testResult.ok ? (
                    <CheckCircle2 className="h-4 w-4" />
                  ) : (
                    <ShieldAlert className="h-4 w-4" />
                  )}
                  {testResult.ok
                    ? `Connected in ${testResult.latency_ms} ms (${testResult.tls_active ? 'TLS' : 'Plain'})`
                    : `Connection failed (${testResult.latency_ms} ms)`}
                </div>
                {testResult.greeting && (
                  <div className="font-mono mt-1 opacity-85">{testResult.greeting}</div>
                )}
                {testResult.error && <div className="mt-1">{testResult.error}</div>}
              </div>
            )}

            <div className="flex justify-between items-center gap-2 pt-3 border-t" style={{ borderColor: 'var(--velo-border)' }}>
              <button
                type="button"
                disabled={testing || !editing.host}
                onClick={() => runTest(editing)}
                className="velo-btn"
              >
                {testing ? 'Testing...' : 'Test Connection'}
              </button>
              <div className="flex gap-2">
                <button type="button" onClick={() => setEditing(null)} className="velo-btn">
                  Cancel
                </button>
                <button type="submit" className="velo-btn velo-btn-primary">
                  Save Server
                </button>
              </div>
            </div>
          </form>
        </div>
      )}
    </div>
  );
};
