import React, { useEffect, useMemo, useRef, useState } from 'react';
import {
  Activity,
  CircleArrowUp,
  Clock,
  Cpu,
  Download,
  Filter,
  Gauge,
  History,
  ListOrdered,
  Network,
  Palette,
  Pause,
  Pencil,
  Play,
  Plus,
  Search,
  Server,
  Settings,
  Terminal,
} from 'lucide-react';
import type { PageId } from '../api/types';
import { THEME_PRESETS } from '../store/theme';

interface CommandItem {
  id: string;
  label: string;
  group: string;
  shortcut?: string;
  icon: React.ReactNode;
  run: () => void;
}

interface Props {
  open: boolean;
  paused: boolean;
  seasonOrder: boolean;
  hasFleet?: boolean;
  onClose: () => void;
  onNavigate: (page: PageId) => void;
  onOpenAdd: () => void;
  onTogglePause: () => void;
  onToggleSeasonOrder: () => void;
  onSortByEpisode: () => void;
  onToggleLogs: () => void;
  onCheckUpdates: () => void;
  onRenameTab: () => void;
  onSetSpeed: (kbps: number) => void;
  onApplyPreset: (presetId: string) => void;
}

export const CommandPalette: React.FC<Props> = ({
  open,
  paused,
  seasonOrder,
  hasFleet = false,
  onClose,
  onNavigate,
  onOpenAdd,
  onTogglePause,
  onToggleSeasonOrder,
  onSortByEpisode,
  onToggleLogs,
  onCheckUpdates,
  onRenameTab,
  onSetSpeed,
  onApplyPreset,
}) => {
  const [query, setQuery] = useState('');
  const [active, setActive] = useState(0);
  const inputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (open) {
      setQuery('');
      setActive(0);
      setTimeout(() => inputRef.current?.focus(), 10);
    }
  }, [open]);

  const items: CommandItem[] = useMemo(
    () => [
      { id: 'add', label: 'Add NZB Download', group: 'Actions', shortcut: 'A', icon: <Plus className="h-4 w-4" />, run: onOpenAdd },
      {
        id: 'pause',
        label: paused ? 'Resume All Downloads' : 'Pause All Downloads',
        group: 'Actions',
        shortcut: 'P',
        icon: paused ? <Play className="h-4 w-4" /> : <Pause className="h-4 w-4" />,
        run: onTogglePause,
      },
      { id: 'logs', label: 'Toggle Live Log Console', group: 'Actions', shortcut: 'L', icon: <Terminal className="h-4 w-4" />, run: onToggleLogs },
      {
        id: 'season-order-toggle',
        label: seasonOrder
          ? 'Disable Episode Season Order Auto-Priority'
          : 'Enable Episode Season Order Auto-Priority (S01E01 → ...)',
        group: 'Actions',
        icon: <ListOrdered className="h-4 w-4" />,
        run: onToggleSeasonOrder,
      },
      {
        id: 'sort-episode',
        label: 'Sort Queue by Season & Episode (S01E01 → ...)',
        group: 'Actions',
        icon: <ListOrdered className="h-4 w-4" />,
        run: onSortByEpisode,
      },
      { id: 'check-updates', label: 'Check for VeloNZB Updates', group: 'Actions', icon: <CircleArrowUp className="h-4 w-4" />, run: onCheckUpdates },
      { id: 'rename-tab', label: 'Rename Browser Tab / Instance', group: 'Actions', icon: <Pencil className="h-4 w-4" />, run: onRenameTab },
      { id: 'sp0', label: 'Speed Limit: Unlimited', group: 'Bandwidth', icon: <Gauge className="h-4 w-4" />, run: () => onSetSpeed(0) },
      { id: 'sp50', label: 'Speed Limit: 50 MB/s', group: 'Bandwidth', icon: <Gauge className="h-4 w-4" />, run: () => onSetSpeed(50 * 1024) },
      { id: 'sp20', label: 'Speed Limit: 20 MB/s', group: 'Bandwidth', icon: <Gauge className="h-4 w-4" />, run: () => onSetSpeed(20 * 1024) },
      { id: 'sp5', label: 'Speed Limit: 5 MB/s', group: 'Bandwidth', icon: <Gauge className="h-4 w-4" />, run: () => onSetSpeed(5 * 1024) },
      ...(hasFleet
        ? [
            {
              id: 'nav-f',
              label: 'Go to Shared Fleet Dashboard',
              group: 'Navigate',
              shortcut: 'G F',
              icon: <Network className="h-4 w-4" />,
              run: () => onNavigate('fleet'),
            },
          ]
        : []),
      { id: 'nav-d', label: 'Go to Dashboard', group: 'Navigate', shortcut: 'G D', icon: <Activity className="h-4 w-4" />, run: () => onNavigate('dashboard') },
      { id: 'nav-q', label: 'Go to Queue', group: 'Navigate', shortcut: 'G Q', icon: <Download className="h-4 w-4" />, run: () => onNavigate('queue') },
      { id: 'nav-h', label: 'Go to History', group: 'Navigate', shortcut: 'G H', icon: <History className="h-4 w-4" />, run: () => onNavigate('history') },
      { id: 'nav-s', label: 'Go to Servers', group: 'Navigate', shortcut: 'G S', icon: <Server className="h-4 w-4" />, run: () => onNavigate('servers') },
      { id: 'nav-r', label: 'Go to Rule Engine', group: 'Navigate', shortcut: 'G R', icon: <Filter className="h-4 w-4" />, run: () => onNavigate('rules') },
      { id: 'nav-a', label: 'Go to Automation (RSS, Schedule, Webhooks)', group: 'Navigate', shortcut: 'G A', icon: <Clock className="h-4 w-4" />, run: () => onNavigate('automation') },
      { id: 'nav-c', label: 'Go to Customize UI Studio', group: 'Navigate', shortcut: 'G C', icon: <Palette className="h-4 w-4" />, run: () => onNavigate('customize') },
      { id: 'nav-cfg', label: 'Go to Settings & *arr API', group: 'Navigate', shortcut: 'G ,', icon: <Settings className="h-4 w-4" />, run: () => onNavigate('settings') },
      ...THEME_PRESETS.map((p) => ({
        id: `theme-${p.id}`,
        label: `Switch Theme: ${p.name}`,
        group: 'Themes',
        icon: <Cpu className="h-4 w-4" style={{ color: p.colors.accent }} />,
        run: () => onApplyPreset(p.id),
      })),
    ],
    [
      paused,
      seasonOrder,
      hasFleet,
      onNavigate,
      onOpenAdd,
      onTogglePause,
      onToggleSeasonOrder,
      onSortByEpisode,
      onToggleLogs,
      onCheckUpdates,
      onRenameTab,
      onSetSpeed,
      onApplyPreset,
    ],
  );

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return items;
    return items.filter(
      (i) => i.label.toLowerCase().includes(q) || i.group.toLowerCase().includes(q),
    );
  }, [items, query]);

  if (!open) return null;

  const exec = (item: CommandItem) => {
    onClose();
    item.run();
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-start justify-center pt-[12vh] px-4"
      style={{ backgroundColor: 'rgba(2, 6, 15, 0.68)', backdropFilter: 'blur(5px)' }}
      onClick={onClose}
    >
      <div
        onClick={(e) => e.stopPropagation()}
        className="velo-card w-full max-w-lg overflow-hidden shadow-2xl"
      >
        <div
          className="flex items-center gap-2.5 px-4 py-3 border-b"
          style={{ borderColor: 'var(--velo-border)' }}
        >
          <Search className="h-4 w-4 shrink-0" style={{ color: 'var(--velo-accent)' }} />
          <input
            ref={inputRef}
            type="text"
            placeholder="Type a command, page, speed cap, or theme..."
            className="w-full bg-transparent text-sm outline-none"
            value={query}
            onChange={(e) => {
              setQuery(e.target.value);
              setActive(0);
            }}
            onKeyDown={(e) => {
              if (e.key === 'Escape') onClose();
              else if (e.key === 'ArrowDown') {
                e.preventDefault();
                setActive((a) => Math.min(filtered.length - 1, a + 1));
              } else if (e.key === 'ArrowUp') {
                e.preventDefault();
                setActive((a) => Math.max(0, a - 1));
              } else if (e.key === 'Enter' && filtered[active]) {
                e.preventDefault();
                exec(filtered[active]);
              }
            }}
          />
          <kbd
            className="px-1.5 py-0.5 text-[10px] rounded border"
            style={{ borderColor: 'var(--velo-border)', color: 'var(--velo-muted)' }}
          >
            ESC
          </kbd>
        </div>

        <div className="max-h-80 overflow-y-auto p-1.5">
          {filtered.length === 0 ? (
            <div className="p-6 text-center text-xs" style={{ color: 'var(--velo-muted)' }}>
              No matching commands
            </div>
          ) : (
            filtered.map((item, idx) => (
              <button
                key={item.id}
                onMouseEnter={() => setActive(idx)}
                onClick={() => exec(item)}
                className="w-full flex items-center justify-between gap-2 px-3 py-2 rounded-lg text-left text-sm transition-colors cursor-pointer"
                style={{
                  backgroundColor: idx === active ? 'var(--velo-elevated)' : 'transparent',
                  color: idx === active ? 'var(--velo-text)' : 'var(--velo-muted)',
                }}
              >
                <span className="flex items-center gap-2.5 truncate">
                  <span style={{ color: idx === active ? 'var(--velo-accent)' : undefined }}>
                    {item.icon}
                  </span>
                  <span className="truncate">{item.label}</span>
                </span>
                <span className="flex items-center gap-2 shrink-0">
                  <span className="text-[10px] opacity-60">{item.group}</span>
                  {item.shortcut && (
                    <kbd
                      className="px-1.5 py-0.5 text-[10px] rounded border font-mono"
                      style={{ borderColor: 'var(--velo-border)' }}
                    >
                      {item.shortcut}
                    </kbd>
                  )}
                </span>
              </button>
            ))
          )}
        </div>
      </div>
    </div>
  );
};
