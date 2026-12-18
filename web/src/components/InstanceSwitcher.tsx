import React, { useEffect, useRef, useState } from 'react';
import {
  Check,
  ChevronDown,
  CircleArrowUp,
  ExternalLink,
  LayoutDashboard,
  Network,
  RefreshCw,
  Settings,
} from 'lucide-react';
import { api } from '../api/client';
import type { InstanceLiveStatus, UiPreferences } from '../api/types';
import { formatSpeed } from '../utils/format';

interface Props {
  localName: string;
  localVersion: string;
  localSpeedBps: number;
  localPaused: boolean;
  localQueueCount: number;
  localUpdateAvailable: string | null;
  activeInstanceId: string | null;
  onFleetPage: boolean;
  siblings: InstanceLiveStatus[];
  speedUnit: UiPreferences['speedUnit'];
  onOpenFleetDashboard: () => void;
  onSelectInstance: (instanceId: string | null) => void;
  onRefreshFleet: () => void;
  onManageInstances: () => void;
  onToast: (kind: 'success' | 'error' | 'info', msg: string) => void;
}

export const InstanceSwitcher: React.FC<Props> = ({
  localName,
  localVersion,
  localSpeedBps,
  localPaused,
  localQueueCount,
  localUpdateAvailable,
  activeInstanceId,
  onFleetPage,
  siblings,
  speedUnit,
  onOpenFleetDashboard,
  onSelectInstance,
  onRefreshFleet,
  onManageInstances,
  onToast,
}) => {
  const [open, setOpen] = useState(false);
  const [busy, setBusy] = useState(false);
  const wrapRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    const onDocClick = (e: MouseEvent) => {
      if (wrapRef.current && !wrapRef.current.contains(e.target as Node)) {
        setOpen(false);
      }
    };
    document.addEventListener('mousedown', onDocClick);
    return () => document.removeEventListener('mousedown', onDocClick);
  }, [open]);

  if (siblings.length === 0) return null;

  const onlineSiblings = siblings.filter((s) => s.online);
  const totalInstances = 1 + siblings.length;
  const totalOnline = 1 + onlineSiblings.length;
  const combinedSpeed =
    localSpeedBps + onlineSiblings.reduce((acc, s) => acc + s.speed_bps, 0);
  const combinedQueue =
    localQueueCount + onlineSiblings.reduce((acc, s) => acc + s.queue_count, 0);
  const updatableCount =
    (localUpdateAvailable ? 1 : 0) +
    onlineSiblings.filter((s) => Boolean(s.update_available)).length;

  const activeSibling = activeInstanceId
    ? siblings.find((s) => s.id === activeInstanceId) || null
    : null;

  const handleCheckAll = async () => {
    setBusy(true);
    try {
      const results = await api.fleetCheckUpdates();
      onRefreshFleet();
      const summary = results.map((r) => `${r.name}: ${r.message}`).join(' · ');
      onToast('info', summary);
    } catch (e) {
      onToast('error', e instanceof Error ? e.message : 'Fleet update check failed');
    } finally {
      setBusy(false);
    }
  };

  const handleUpdateAll = async () => {
    if (
      !confirm(
        `Start verified self-update (waiting for active downloads to finish) on ${updatableCount} instance(s)?`,
      )
    ) {
      return;
    }
    setBusy(true);
    try {
      const results = await api.fleetUpdateAll(true);
      onRefreshFleet();
      const okCount = results.filter((r) => r.ok).length;
      const summary = results.map((r) => `${r.name}: ${r.message}`).join(' · ');
      onToast(okCount === results.length ? 'success' : 'info', summary);
      setOpen(false);
    } catch (e) {
      onToast('error', e instanceof Error ? e.message : 'Fleet update failed');
    } finally {
      setBusy(false);
    }
  };

  return (
    <div ref={wrapRef} className="relative">
      <button
        type="button"
        onClick={() => {
          const next = !open;
          setOpen(next);
          if (next) onRefreshFleet();
        }}
        className="flex items-center gap-2 px-2.5 py-1.5 rounded-lg text-xs border transition-colors cursor-pointer"
        style={{
          backgroundColor: activeSibling
            ? 'color-mix(in srgb, var(--velo-accent-2) 14%, var(--velo-bg))'
            : 'var(--velo-bg)',
          borderColor: open || activeSibling || onFleetPage ? 'var(--velo-accent)' : 'var(--velo-border)',
        }}
        title="Open Shared Fleet Dashboard or switch active VeloNZB instance in-tab"
      >
        <Network className="h-3.5 w-3.5 shrink-0" style={{ color: 'var(--velo-accent)' }} />
        <span className="font-semibold hidden sm:inline max-w-[160px] truncate">
          {activeSibling
            ? activeSibling.tab_title || activeSibling.name
            : `Fleet (${totalOnline}/${totalInstances})`}
        </span>
        {combinedSpeed > 0 && (
          <span className="hidden lg:inline tabular-nums" style={{ color: 'var(--velo-accent)' }}>
            {formatSpeed(combinedSpeed, speedUnit)}
          </span>
        )}
        {combinedQueue > 0 && (
          <span
            className="velo-badge !text-[10px] !py-0 tabular-nums"
            style={{ backgroundColor: 'var(--velo-elevated)', color: 'var(--velo-text)' }}
          >
            {combinedQueue}q
          </span>
        )}
        {updatableCount > 0 && (
          <span
            className="h-2 w-2 rounded-full bg-emerald-400 shrink-0"
            title={`${updatableCount} instance(s) have an update available`}
          />
        )}
        <ChevronDown className="h-3 w-3 opacity-65" />
      </button>

      {open && (
        <div
          className="absolute right-0 md:left-0 md:right-auto mt-2 w-80 sm:w-96 velo-card shadow-2xl z-50 overflow-hidden text-xs"
          style={{ borderColor: 'var(--velo-border)' }}
        >
          {/* Shared Fleet Dashboard Banner CTA */}
          <div
            className="px-3.5 py-2.5 border-b flex items-center justify-between gap-2"
            style={{ borderColor: 'var(--velo-border)', backgroundColor: 'var(--velo-bg)' }}
          >
            <button
              type="button"
              onClick={() => {
                setOpen(false);
                onOpenFleetDashboard();
              }}
              className="flex items-center gap-2.5 text-left min-w-0 flex-1 group cursor-pointer"
            >
              <div
                className="h-8 w-8 rounded-lg flex items-center justify-center shrink-0"
                style={{
                  backgroundColor: 'color-mix(in srgb, var(--velo-accent) 16%, transparent)',
                  color: 'var(--velo-accent)',
                }}
              >
                <LayoutDashboard className="h-4 w-4" />
              </div>
              <div className="min-w-0">
                <div className="font-semibold flex items-center gap-1.5 group-hover:underline">
                  <span>Shared Fleet Dashboard</span>
                  {onFleetPage && (
                    <span
                      className="velo-badge !text-[10px] !py-0"
                      style={{
                        backgroundColor: 'color-mix(in srgb, var(--velo-accent) 18%, transparent)',
                        color: 'var(--velo-accent)',
                      }}
                    >
                      Active
                    </span>
                  )}
                </div>
                <div className="text-[11px] tabular-nums" style={{ color: 'var(--velo-muted)' }}>
                  {totalOnline}/{totalInstances} online · {formatSpeed(combinedSpeed, speedUnit)} ·{' '}
                  {combinedQueue} queued
                </div>
              </div>
            </button>
            <button
              type="button"
              onClick={onRefreshFleet}
              className="velo-btn !p-1.5 shrink-0"
              title="Refresh fleet status"
            >
              <RefreshCw className={`h-3.5 w-3.5 ${busy ? 'animate-spin' : ''}`} />
            </button>
          </div>

          <div
            className="px-3.5 py-1.5 text-[10px] uppercase tracking-wider font-semibold"
            style={{ color: 'var(--velo-muted)', backgroundColor: 'var(--velo-surface)' }}
          >
            Switch Instance In-Tab
          </div>

          <div className="divide-y max-h-80 overflow-y-auto" style={{ borderColor: 'var(--velo-border)' }}>
            {/* Local Host Instance */}
            <div
              onClick={() => {
                setOpen(false);
                onSelectInstance(null);
              }}
              className="px-3.5 py-2.5 flex items-center justify-between gap-2 hover:bg-white/[0.03] cursor-pointer"
              style={{
                backgroundColor:
                  activeInstanceId === null && !onFleetPage
                    ? 'color-mix(in srgb, var(--velo-accent) 8%, transparent)'
                    : undefined,
              }}
            >
              <div className="min-w-0 flex-1">
                <div className="flex items-center gap-1.5">
                  <span className="h-2 w-2 rounded-full bg-emerald-400 shrink-0" />
                  <span className="font-semibold truncate">{localName}</span>
                  <span
                    className="velo-badge !text-[10px] !py-0"
                    style={{
                      backgroundColor: 'color-mix(in srgb, var(--velo-accent) 16%, transparent)',
                      color: 'var(--velo-accent)',
                    }}
                  >
                    Host
                  </span>
                  <span className="font-mono text-[10px] opacity-60">v{localVersion}</span>
                </div>
                <div className="text-[11px] tabular-nums mt-0.5 pl-3.5" style={{ color: 'var(--velo-muted)' }}>
                  {localPaused ? 'Paused' : formatSpeed(localSpeedBps, speedUnit)} ·{' '}
                  {localQueueCount} queued
                </div>
              </div>
              <div className="flex items-center gap-1.5 shrink-0">
                {localUpdateAvailable && (
                  <span className="velo-badge !text-[10px] bg-emerald-500/20 text-emerald-300">
                    v{localUpdateAvailable}
                  </span>
                )}
                {activeInstanceId === null && !onFleetPage && (
                  <Check className="h-3.5 w-3.5" style={{ color: 'var(--velo-accent)' }} />
                )}
              </div>
            </div>

            {/* Linked Sibling Instances */}
            {siblings.map((s) => {
              const isSelected = activeInstanceId === s.id && !onFleetPage;
              return (
                <div
                  key={s.id}
                  onClick={() => {
                    if (!s.online) {
                      onToast('error', `${s.name} is offline: ${s.error || 'unreachable'}`);
                      return;
                    }
                    setOpen(false);
                    onSelectInstance(s.id);
                  }}
                  className={`px-3.5 py-2.5 flex items-center justify-between gap-2 ${
                    s.online ? 'hover:bg-white/[0.03] cursor-pointer' : 'opacity-75'
                  }`}
                  style={{
                    backgroundColor: isSelected
                      ? 'color-mix(in srgb, var(--velo-accent) 10%, transparent)'
                      : undefined,
                  }}
                >
                  <div className="min-w-0 flex-1">
                    <div className="flex items-center gap-1.5">
                      <span
                        className={`h-2 w-2 rounded-full shrink-0 ${
                          s.online ? 'bg-emerald-400' : 'bg-rose-400'
                        }`}
                      />
                      <span className="font-semibold truncate">{s.tab_title || s.name}</span>
                      {s.version && (
                        <span className="font-mono text-[10px] opacity-60">v{s.version}</span>
                      )}
                      {s.update_available && (
                        <span className="velo-badge !text-[10px] !py-0 bg-emerald-500/20 text-emerald-300">
                          v{s.update_available}
                        </span>
                      )}
                    </div>
                    <div
                      className="text-[11px] tabular-nums mt-0.5 pl-3.5 truncate"
                      style={{ color: 'var(--velo-muted)' }}
                    >
                      {s.online ? (
                        <>
                          {s.paused ? 'Paused' : formatSpeed(s.speed_bps, speedUnit)} ·{' '}
                          {s.queue_count} queued · {s.active_connections}/{s.total_connections} conn
                        </>
                      ) : (
                        <span className="text-rose-400" title={s.error || undefined}>
                          {s.error || 'Offline'}
                        </span>
                      )}
                    </div>
                  </div>
                  <div className="flex items-center gap-1.5 shrink-0">
                    {isSelected && (
                      <Check className="h-3.5 w-3.5" style={{ color: 'var(--velo-accent)' }} />
                    )}
                    <a
                      href={s.web_url || s.url}
                      target="_blank"
                      rel="noreferrer"
                      onClick={(e) => e.stopPropagation()}
                      className="velo-btn !p-1"
                      title={`Pop out ${s.tab_title || s.name} in a new tab`}
                    >
                      <ExternalLink className="h-3 w-3" />
                    </a>
                  </div>
                </div>
              );
            })}
          </div>

          <div
            className="px-3 py-2.5 border-t flex flex-wrap items-center justify-between gap-2"
            style={{ borderColor: 'var(--velo-border)', backgroundColor: 'var(--velo-bg)' }}
          >
            <div className="flex items-center gap-1.5">
              <button
                type="button"
                disabled={busy}
                onClick={handleCheckAll}
                className="velo-btn !py-1 !px-2 !text-[11px]"
              >
                <RefreshCw className={`h-3 w-3 ${busy ? 'animate-spin' : ''}`} /> Check Updates
              </button>
              {updatableCount > 0 && (
                <button
                  type="button"
                  disabled={busy}
                  onClick={handleUpdateAll}
                  className="velo-btn velo-btn-primary !py-1 !px-2 !text-[11px]"
                >
                  <CircleArrowUp className="h-3 w-3" /> Update All ({updatableCount})
                </button>
              )}
            </div>
            <button
              type="button"
              onClick={() => {
                setOpen(false);
                onManageInstances();
              }}
              className="velo-btn !py-1 !px-2 !text-[11px]"
            >
              <Settings className="h-3 w-3" /> Configure
            </button>
          </div>
        </div>
      )}
    </div>
  );
};
