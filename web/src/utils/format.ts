import type { UiPreferences } from '../api/types';

export function formatBytes(bytes: number, decimals = 1): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return '0 B';
  const k = 1024;
  const sizes = ['B', 'KiB', 'MiB', 'GiB', 'TiB', 'PiB'];
  const i = Math.min(Math.floor(Math.log(bytes) / Math.log(k)), sizes.length - 1);
  const val = bytes / Math.pow(k, i);
  return `${val.toFixed(i === 0 ? 0 : decimals)} ${sizes[i]}`;
}

export function formatSpeed(bps: number, unit: UiPreferences['speedUnit'] = 'MB/s'): string {
  if (!Number.isFinite(bps) || bps <= 0) {
    return unit === 'Mbps' ? '0.0 Mbps' : `0.0 ${unit}`;
  }
  if (unit === 'Mbps') {
    const mbps = (bps * 8) / 1_000_000;
    return mbps >= 1000 ? `${(mbps / 1000).toFixed(2)} Gbps` : `${mbps.toFixed(1)} Mbps`;
  }
  const div = unit === 'MiB/s' ? 1024 : 1000;
  if (bps < div * div) {
    const lbl = unit === 'MiB/s' ? 'KiB/s' : 'KB/s';
    return `${(bps / div).toFixed(0)} ${lbl}`;
  }
  if (bps >= div * div * div) {
    const lbl = unit === 'MiB/s' ? 'GiB/s' : 'GB/s';
    return `${(bps / (div * div * div)).toFixed(2)} ${lbl}`;
  }
  return `${(bps / (div * div)).toFixed(1)} ${unit}`;
}

export function formatDuration(secs: number | null | undefined): string {
  if (secs === null || secs === undefined || !Number.isFinite(secs) || secs < 0) return '—';
  const s = Math.floor(secs);
  if (s < 60) return `${s}s`;
  const m = Math.floor(s / 60);
  const remS = s % 60;
  if (m < 60) return `${m}m ${remS}s`;
  const h = Math.floor(m / 60);
  const remM = m % 60;
  if (h < 24) return `${h}h ${remM}m`;
  const d = Math.floor(h / 24);
  return `${d}d ${h % 24}h`;
}

export function formatRelativeTime(iso: string | null | undefined): string {
  if (!iso) return 'Never';
  const dt = new Date(iso);
  const diff = (Date.now() - dt.getTime()) / 1000;
  if (diff < 60) return `${Math.max(0, Math.floor(diff))}s ago`;
  if (diff < 3600) return `${Math.floor(diff / 60)}m ago`;
  if (diff < 86400) return `${Math.floor(diff / 3600)}h ago`;
  return `${Math.floor(diff / 86400)}d ago`;
}

export function priorityLabel(p: number): string {
  if (p >= 2) return 'Force';
  if (p === 1) return 'High';
  if (p === 0) return 'Normal';
  if (p === -1) return 'Low';
  if (p === -2) return 'Paused';
  return String(p);
}

export function ppLabel(pp: number): string {
  switch (pp) {
    case 0:
      return 'Download Only';
    case 1:
      return '+Repair';
    case 2:
      return '+Unpack';
    default:
      return '+Delete';
  }
}

export function statusColor(status: string): string {
  switch (status) {
    case 'downloading':
      return '#22d3ee';
    case 'queued':
      return '#94a3b8';
    case 'paused':
      return '#f59e0b';
    case 'verifying':
      return '#818cf8';
    case 'repairing':
      return '#fb923c';
    case 'extracting':
      return '#a78bfa';
    case 'moving':
    case 'running_script':
      return '#38bdf8';
    case 'completed':
      return '#10b981';
    case 'failed':
      return '#ef4444';
    default:
      return '#94a3b8';
  }
}
