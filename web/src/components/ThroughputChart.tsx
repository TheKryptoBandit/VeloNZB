import React, { useMemo, useState } from 'react';
import type { ServerRuntimeStats, TelemetrySnapshot, UiPreferences } from '../api/types';
import { formatSpeed } from '../utils/format';

interface Props {
  history: TelemetrySnapshot[];
  servers: ServerRuntimeStats[];
  style: UiPreferences['chartStyle'];
  speedUnit: UiPreferences['speedUnit'];
  height?: number;
}

const SERVER_COLORS = ['#22d3ee', '#818cf8', '#10b981', '#f59e0b', '#f43f5e', '#38bdf8', '#a78bfa'];

export const ThroughputChart: React.FC<Props> = ({
  history,
  servers,
  style,
  speedUnit,
  height = 220,
}) => {
  const [windowSec, setWindowSec] = useState<60 | 180 | 300>(120 as 180);
  const [showPerServer, setShowPerServer] = useState(false);
  const [hoverIdx, setHoverIdx] = useState<number | null>(null);

  const actualWindow = windowSec === 60 ? 60 : windowSec === 300 ? 300 : 120;

  const series = useMemo(() => {
    const slice = history.slice(-actualWindow);
    if (slice.length >= actualWindow) return slice;
    const padCount = actualWindow - slice.length;
    const firstTs = slice[0]?.timestamp ?? Math.floor(Date.now() / 1000);
    const padded: TelemetrySnapshot[] = [];
    for (let i = padCount; i > 0; i--) {
      padded.push({
        timestamp: firstTs - i,
        speed_bps: 0,
        speed_limit_kbps: 0,
        speed_limit_percent: 100,
        paused: false,
        postproc_paused: false,
        articles_per_sec: 0,
        active_connections: 0,
        total_connections: 0,
        cache_used_bytes: 0,
        cache_limit_bytes: 0,
        cache_flushes_total: 0,
        disk_write_bps: 0,
        cpu_percent: 0,
        memory_rss_bytes: 0,
        memory_total_bytes: 0,
        incomplete_free_bytes: 0,
        incomplete_total_bytes: 0,
        complete_free_bytes: 0,
        complete_total_bytes: 0,
        queue_count: 0,
        queue_remaining_bytes: 0,
        active_direct_unpacks: 0,
        active_postprocs: 0,
        yenc_simd_backend: '',
        per_server_bps: {},
      });
    }
    return [...padded, ...slice];
  }, [history, actualWindow]);

  const width = 760;
  const padL = 8;
  const padR = 8;
  const padT = 14;
  const padB = 22;
  const innerW = width - padL - padR;
  const innerH = height - padT - padB;

  const stats = useMemo(() => {
    let peak = 0;
    let sum = 0;
    let count = 0;
    for (const p of series) {
      if (p.speed_bps > peak) peak = p.speed_bps;
      if (p.speed_bps > 0) {
        sum += p.speed_bps;
        count++;
      }
    }
    const maxY = Math.max(peak * 1.15, 1024 * 1024); // at least 1 MB/s scale when idle
    return {
      peak,
      avg: count > 0 ? sum / count : 0,
      maxY,
    };
  }, [series]);

  const xAt = (i: number) =>
    padL + (series.length <= 1 ? innerW : (i / (series.length - 1)) * innerW);
  const yAt = (bps: number) =>
    padT + innerH - Math.min(1, Math.max(0, bps / stats.maxY)) * innerH;

  const totalPath = useMemo(() => {
    return series
      .map((p, i) => `${i === 0 ? 'M' : 'L'}${xAt(i).toFixed(1)},${yAt(p.speed_bps).toFixed(1)}`)
      .join(' ');
  }, [series, stats.maxY, height]);

  const areaPath = useMemo(() => {
    if (series.length === 0) return '';
    return `${totalPath} L${xAt(series.length - 1).toFixed(1)},${(padT + innerH).toFixed(1)} L${padL},${(padT + innerH).toFixed(1)} Z`;
  }, [totalPath, series.length, innerH]);

  const diskPath = useMemo(() => {
    return series
      .map((p, i) => `${i === 0 ? 'M' : 'L'}${xAt(i).toFixed(1)},${yAt(p.disk_write_bps).toFixed(1)}`)
      .join(' ');
  }, [series, stats.maxY, height]);

  const hovered = hoverIdx !== null ? series[hoverIdx] : null;
  const limitBps = (series[series.length - 1]?.speed_limit_kbps ?? 0) * 1024;

  const onMouseMove = (e: React.MouseEvent<SVGSVGElement>) => {
    const rect = e.currentTarget.getBoundingClientRect();
    const ratio = (e.clientX - rect.left) / rect.width;
    const idx = Math.round(ratio * (series.length - 1));
    setHoverIdx(Math.max(0, Math.min(series.length - 1, idx)));
  };

  return (
    <div className="flex flex-col gap-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-4 text-xs" style={{ color: 'var(--velo-muted)' }}>
          <span className="flex items-center gap-1.5">
            <span
              className="inline-block h-2 w-2 rounded-full"
              style={{ backgroundColor: 'var(--velo-accent)' }}
            />
            Peak:{' '}
            <strong className="tabular-nums" style={{ color: 'var(--velo-text)' }}>
              {formatSpeed(stats.peak, speedUnit)}
            </strong>
          </span>
          <span>
            Avg:{' '}
            <strong className="tabular-nums" style={{ color: 'var(--velo-text)' }}>
              {formatSpeed(stats.avg, speedUnit)}
            </strong>
          </span>
          <span className="hidden sm:inline-flex items-center gap-1.5">
            <span
              className="inline-block h-0.5 w-3"
              style={{ backgroundColor: 'var(--velo-accent-2)' }}
            />
            Disk Flush
          </span>
        </div>

        <div className="flex items-center gap-1.5 text-xs">
          {servers.length > 0 && (
            <button
              onClick={() => setShowPerServer((v) => !v)}
              className="velo-btn !py-1 !px-2 !text-xs"
              style={
                showPerServer
                  ? {
                      borderColor: 'var(--velo-accent)',
                      color: 'var(--velo-accent)',
                    }
                  : undefined
              }
            >
              Per-Server
            </button>
          )}
          {([
            [60, '1m'],
            [180, '2m'],
            [300, '5m'],
          ] as const).map(([val, lbl]) => (
            <button
              key={val}
              onClick={() => setWindowSec(val)}
              className="velo-btn !py-1 !px-2 !text-xs"
              style={
                windowSec === val
                  ? {
                      borderColor: 'var(--velo-accent)',
                      color: 'var(--velo-accent)',
                    }
                  : undefined
              }
            >
              {lbl}
            </button>
          ))}
        </div>
      </div>

      <div className="relative w-full">
        <svg
          viewBox={`0 0 ${width} ${height}`}
          className="w-full overflow-visible select-none"
          style={{ height }}
          onMouseMove={onMouseMove}
          onMouseLeave={() => setHoverIdx(null)}
        >
          <defs>
            <linearGradient id="veloSpeedGrad" x1="0" y1="0" x2="0" y2="1">
              <stop offset="0%" stopColor="var(--velo-accent)" stopOpacity="0.42" />
              <stop offset="100%" stopColor="var(--velo-accent)" stopOpacity="0.01" />
            </linearGradient>
          </defs>

          {/* Horizontal grid lines */}
          {[0.25, 0.5, 0.75, 1].map((frac) => {
            const y = padT + innerH * (1 - frac);
            return (
              <g key={frac}>
                <line
                  x1={padL}
                  y1={y}
                  x2={width - padR}
                  y2={y}
                  stroke="var(--velo-border)"
                  strokeDasharray="3 4"
                  strokeWidth="1"
                />
                <text
                  x={padL + 4}
                  y={y - 4}
                  fontSize="10"
                  fill="var(--velo-muted)"
                  opacity="0.75"
                >
                  {formatSpeed(stats.maxY * frac, speedUnit)}
                </text>
              </g>
            );
          })}

          {/* Baseline */}
          <line
            x1={padL}
            y1={padT + innerH}
            x2={width - padR}
            y2={padT + innerH}
            stroke="var(--velo-border)"
            strokeWidth="1"
          />

          {/* Speed limit line if within visible range */}
          {limitBps > 0 && limitBps <= stats.maxY && (
            <g>
              <line
                x1={padL}
                y1={yAt(limitBps)}
                x2={width - padR}
                y2={yAt(limitBps)}
                stroke="#f59e0b"
                strokeDasharray="6 4"
                strokeWidth="1.2"
              />
              <text
                x={width - padR - 4}
                y={yAt(limitBps) - 4}
                textAnchor="end"
                fontSize="10"
                fill="#f59e0b"
              >
                Cap: {formatSpeed(limitBps, speedUnit)}
              </text>
            </g>
          )}

          {/* Disk write flush line */}
          <path
            d={diskPath}
            fill="none"
            stroke="var(--velo-accent-2)"
            strokeWidth="1.25"
            strokeOpacity="0.55"
            strokeDasharray="2 3"
          />

          {/* Main throughput series */}
          {style === 'bars' ? (
            series.map((p, i) => {
              const barW = Math.max(1.5, innerW / series.length - 1);
              const y = yAt(p.speed_bps);
              const h = Math.max(0, padT + innerH - y);
              return (
                <rect
                  key={i}
                  x={xAt(i) - barW / 2}
                  y={y}
                  width={barW}
                  height={h}
                  rx="1"
                  fill="var(--velo-accent)"
                  opacity={hoverIdx === i ? 1 : 0.72}
                />
              );
            })
          ) : (
            <>
              {style === 'area' && <path d={areaPath} fill="url(#veloSpeedGrad)" />}
              <path
                d={totalPath}
                fill="none"
                stroke="var(--velo-accent)"
                strokeWidth="2.2"
                strokeLinejoin="round"
              />
            </>
          )}

          {/* Optional per-server lines */}
          {showPerServer &&
            servers.map((srv, sIdx) => {
              const col = SERVER_COLORS[sIdx % SERVER_COLORS.length];
              const d = series
                .map(
                  (p, i) =>
                    `${i === 0 ? 'M' : 'L'}${xAt(i).toFixed(1)},${yAt(p.per_server_bps[srv.id] || 0).toFixed(1)}`,
                )
                .join(' ');
              return (
                <path
                  key={srv.id}
                  d={d}
                  fill="none"
                  stroke={col}
                  strokeWidth="1.4"
                  strokeOpacity="0.88"
                />
              );
            })}

          {/* Hover crosshair */}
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
                cy={yAt(hovered.speed_bps)}
                r="4"
                fill="var(--velo-accent)"
                stroke="var(--velo-surface)"
                strokeWidth="2"
              />
            </g>
          )}

          {/* X-axis ticks */}
          <text x={padL} y={height - 4} fontSize="10" fill="var(--velo-muted)">
            -{actualWindow}s
          </text>
          <text
            x={width / 2}
            y={height - 4}
            textAnchor="middle"
            fontSize="10"
            fill="var(--velo-muted)"
          >
            -{Math.round(actualWindow / 2)}s
          </text>
          <text
            x={width - padR}
            y={height - 4}
            textAnchor="end"
            fontSize="10"
            fill="var(--velo-muted)"
          >
            Now
          </text>
        </svg>

        {hoverIdx !== null && hovered && (
          <div
            className="pointer-events-none absolute top-2 right-2 px-3 py-2 text-xs velo-elevated shadow-lg backdrop-blur"
            style={{ minWidth: 165 }}
          >
            <div className="font-semibold tabular-nums" style={{ color: 'var(--velo-accent)' }}>
              {formatSpeed(hovered.speed_bps, speedUnit)}
            </div>
            <div className="tabular-nums" style={{ color: 'var(--velo-muted)' }}>
              Disk: {formatSpeed(hovered.disk_write_bps, speedUnit)}
            </div>
            <div className="tabular-nums" style={{ color: 'var(--velo-muted)' }}>
              {hovered.articles_per_sec.toFixed(0)} art/s · {hovered.active_connections} conns
            </div>
            <div className="text-[10px] mt-0.5 opacity-70">
              {new Date(hovered.timestamp * 1000).toLocaleTimeString()}
            </div>
          </div>
        )}
      </div>

      {showPerServer && servers.length > 0 && (
        <div className="flex flex-wrap gap-3 text-xs">
          {servers.map((s, i) => (
            <span key={s.id} className="inline-flex items-center gap-1.5">
              <span
                className="h-2 w-2 rounded-full"
                style={{ backgroundColor: SERVER_COLORS[i % SERVER_COLORS.length] }}
              />
              <span>{s.name}</span>
              <span className="tabular-nums" style={{ color: 'var(--velo-muted)' }}>
                ({formatSpeed(s.current_bps, speedUnit)})
              </span>
            </span>
          ))}
        </div>
      )}
    </div>
  );
};
