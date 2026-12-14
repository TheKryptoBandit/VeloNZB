import React, { useState } from 'react';
import {
  ArrowDown,
  ArrowUp,
  Download,
  Eye,
  EyeOff,
  Keyboard,
  Palette,
  RotateCcw,
  Upload,
} from 'lucide-react';
import type { UiPreferences } from '../api/types';
import {
  DEFAULT_TAB_TITLE,
  DEFAULT_UI_PREFS,
  formatDocumentTitle,
  MAX_TAB_TITLE_LEN,
  mergeUiPrefs,
  resolveTabTitle,
  THEME_PRESETS,
} from '../store/theme';

interface Props {
  prefs: UiPreferences;
  onChange: (next: UiPreferences) => void;
  onToast: (kind: 'success' | 'error' | 'info', msg: string) => void;
}

const COLOR_FIELDS: { key: keyof UiPreferences; label: string }[] = [
  { key: 'accent', label: 'Primary Accent' },
  { key: 'accentSecondary', label: 'Secondary Accent' },
  { key: 'bgBase', label: 'Canvas Background' },
  { key: 'bgSurface', label: 'Card Surface' },
  { key: 'bgElevated', label: 'Elevated Surface' },
  { key: 'textPrimary', label: 'Primary Text' },
  { key: 'textMuted', label: 'Muted Text' },
  { key: 'borderColor', label: 'Border Color' },
];

export const Customize: React.FC<Props> = ({ prefs, onChange, onToast }) => {
  const [importText, setImportText] = useState('');
  const [showImport, setShowImport] = useState(false);

  const patch = (p: Partial<UiPreferences>) => onChange({ ...prefs, ...p });

  const moveWidget = (idx: number, dir: -1 | 1) => {
    const target = idx + dir;
    if (target < 0 || target >= prefs.widgets.length) return;
    const next = [...prefs.widgets];
    const [m] = next.splice(idx, 1);
    next.splice(target, 0, m);
    patch({ widgets: next });
  };

  return (
    <div className="space-y-6">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h1 className="text-xl font-bold tracking-tight flex items-center gap-2">
            <Palette className="h-5 w-5" style={{ color: 'var(--velo-accent)' }} />
            UI Customization Studio
          </h1>
          <p className="text-xs" style={{ color: 'var(--velo-muted)' }}>
            Every change previews instantaneously and syncs automatically to your VeloNZB server config
          </p>
        </div>
        <div className="flex items-center gap-2">
          <button
            onClick={() => {
              const { tabTitle: _omit, ...themeOnly } = prefs;
              const json = JSON.stringify(themeOnly, null, 2);
              navigator.clipboard?.writeText(json);
              onToast('success', 'Copied theme & layout JSON to clipboard');
            }}
            className="velo-btn !text-xs"
          >
            <Download className="h-3.5 w-3.5" /> Export JSON
          </button>
          <button onClick={() => setShowImport((v) => !v)} className="velo-btn !text-xs">
            <Upload className="h-3.5 w-3.5" /> Import JSON
          </button>
          <button
            onClick={() => {
              onChange({ ...DEFAULT_UI_PREFS, tabTitle: prefs.tabTitle });
              onToast('info', 'Reset theme & layout to defaults');
            }}
            className="velo-btn !text-xs"
          >
            <RotateCcw className="h-3.5 w-3.5" /> Reset
          </button>
        </div>
      </div>

      {showImport && (
        <div className="velo-card p-4 space-y-2 text-xs">
          <div className="font-semibold">Paste Theme / Layout JSON</div>
          <textarea
            rows={5}
            className="velo-input w-full font-mono"
            placeholder='{"preset": "custom", "accent": "#22d3ee", ...}'
            value={importText}
            onChange={(e) => setImportText(e.target.value)}
          />
          <div className="flex justify-end gap-2">
            <button onClick={() => setShowImport(false)} className="velo-btn">
              Cancel
            </button>
            <button
              onClick={() => {
                try {
                  const parsed = JSON.parse(importText);
                  onChange(
                    mergeUiPrefs({
                      ...parsed,
                      tabTitle: typeof parsed.tabTitle === 'string' ? parsed.tabTitle : prefs.tabTitle,
                    }),
                  );
                  setShowImport(false);
                  setImportText('');
                  onToast('success', 'Imported custom theme & layout');
                } catch {
                  onToast('error', 'Invalid JSON payload');
                }
              }}
              className="velo-btn velo-btn-primary"
            >
              Apply Theme
            </button>
          </div>
        </div>
      )}

      {/* Curated Presets */}
      <div className="space-y-2.5">
        <h2 className="text-sm font-semibold">Curated Theme Presets</h2>
        <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 gap-3">
          {THEME_PRESETS.map((preset) => {
            const active = prefs.preset === preset.id;
            return (
              <button
                key={preset.id}
                onClick={() => patch({ preset: preset.id, ...preset.colors })}
                className="velo-card p-3.5 text-left transition-all cursor-pointer space-y-2.5"
                style={{
                  borderColor: active ? preset.colors.accent : undefined,
                  boxShadow: active ? `0 0 0 1px ${preset.colors.accent}` : undefined,
                }}
              >
                <div
                  className="h-12 rounded-lg p-2 flex items-center justify-between border"
                  style={{
                    backgroundColor: preset.colors.bgBase,
                    borderColor: preset.colors.borderColor,
                  }}
                >
                  <div className="flex items-center gap-1.5">
                    <span
                      className="h-5 w-5 rounded-md"
                      style={{ backgroundColor: preset.colors.accent }}
                    />
                    <span
                      className="h-5 w-5 rounded-md"
                      style={{ backgroundColor: preset.colors.accentSecondary }}
                    />
                    <span
                      className="h-5 w-5 rounded-md border"
                      style={{
                        backgroundColor: preset.colors.bgSurface,
                        borderColor: preset.colors.borderColor,
                      }}
                    />
                  </div>
                  <span
                    className="text-[10px] font-mono px-1.5 py-0.5 rounded"
                    style={{
                      backgroundColor: preset.colors.bgElevated,
                      color: preset.colors.textPrimary,
                    }}
                  >
                    84.2 MB/s
                  </span>
                </div>
                <div>
                  <div className="font-semibold text-sm">{preset.name}</div>
                  <div className="text-[11px]" style={{ color: 'var(--velo-muted)' }}>
                    {preset.tagline}
                  </div>
                </div>
              </button>
            );
          })}
        </div>
      </div>

      {/* Color tokens + Layout controls */}
      <div className="grid grid-cols-1 lg:grid-cols-2 gap-4">
        <div className="velo-card p-4 space-y-3">
          <h2 className="text-sm font-semibold">Custom Palette Tokens</h2>
          <div className="grid grid-cols-2 gap-3 text-xs">
            {COLOR_FIELDS.map(({ key, label }) => {
              const val = prefs[key] as string;
              return (
                <label key={key} className="velo-elevated p-2.5 flex items-center justify-between gap-2 cursor-pointer">
                  <div>
                    <div className="font-medium">{label}</div>
                    <div className="font-mono text-[10px] opacity-65">{val}</div>
                  </div>
                  <input
                    type="color"
                    value={val}
                    onChange={(e) => patch({ preset: 'custom', [key]: e.target.value })}
                    className="h-7 w-9 rounded cursor-pointer bg-transparent border-0"
                  />
                </label>
              );
            })}
          </div>
        </div>

        <div className="velo-card p-4 space-y-4 text-xs">
          <h2 className="text-sm font-semibold">Layout, Density & Telemetry Style</h2>

          <label className="flex flex-col gap-1.5">
            <div className="flex justify-between">
              <span style={{ color: 'var(--velo-muted)' }}>Corner Radius</span>
              <strong className="tabular-nums">{prefs.radiusPx}px</strong>
            </div>
            <input
              type="range"
              min={0}
              max={20}
              value={prefs.radiusPx}
              onChange={(e) => patch({ radiusPx: Number(e.target.value) })}
            />
          </label>

          <div className="grid grid-cols-2 gap-3">
            <label className="flex flex-col gap-1">
              <span style={{ color: 'var(--velo-muted)' }}>Row & Card Density</span>
              <select
                className="velo-input"
                value={prefs.density}
                onChange={(e) => patch({ density: e.target.value as UiPreferences['density'] })}
              >
                <option value="compact">Compact (High Density)</option>
                <option value="comfortable">Comfortable</option>
                <option value="spacious">Spacious</option>
              </select>
            </label>
            <label className="flex flex-col gap-1">
              <span style={{ color: 'var(--velo-muted)' }}>Navigation Layout</span>
              <select
                className="velo-input"
                value={prefs.sidebarStyle}
                onChange={(e) => patch({ sidebarStyle: e.target.value as UiPreferences['sidebarStyle'] })}
              >
                <option value="expanded">Expanded Sidebar</option>
                <option value="rail">Compact Icon Rail</option>
                <option value="top">Top Navigation Bar</option>
              </select>
            </label>
            <label className="flex flex-col gap-1">
              <span style={{ color: 'var(--velo-muted)' }}>Throughput Graph Style</span>
              <select
                className="velo-input"
                value={prefs.chartStyle}
                onChange={(e) => patch({ chartStyle: e.target.value as UiPreferences['chartStyle'] })}
              >
                <option value="area">Gradient Area</option>
                <option value="line">Precision Line</option>
                <option value="bars">Telemetry Bars</option>
              </select>
            </label>
            <label className="flex flex-col gap-1">
              <span style={{ color: 'var(--velo-muted)' }}>Typography</span>
              <select
                className="velo-input"
                value={prefs.fontFamily}
                onChange={(e) => patch({ fontFamily: e.target.value as UiPreferences['fontFamily'] })}
              >
                <option value="inter">Inter / Clean Sans</option>
                <option value="system">Native System UI</option>
                <option value="mono">Technical Monospace</option>
              </select>
            </label>
            <label className="flex flex-col gap-1">
              <span style={{ color: 'var(--velo-muted)' }}>Speed Unit</span>
              <select
                className="velo-input"
                value={prefs.speedUnit}
                onChange={(e) => patch({ speedUnit: e.target.value as UiPreferences['speedUnit'] })}
              >
                <option value="MB/s">MB/s (Decimal)</option>
                <option value="MiB/s">MiB/s (Binary)</option>
                <option value="Mbps">Mbps (Network bits)</option>
              </select>
            </label>
            <label className="flex flex-col gap-1">
              <div className="flex items-center justify-between gap-2">
                <span style={{ color: 'var(--velo-muted)' }}>Browser Tab Title</span>
                {prefs.tabTitle.trim() && (
                  <button
                    type="button"
                    onClick={() => patch({ tabTitle: '' })}
                    className="text-[10px] hover:underline cursor-pointer"
                    style={{ color: 'var(--velo-accent)' }}
                  >
                    Reset
                  </button>
                )}
              </div>
              <input
                type="text"
                maxLength={MAX_TAB_TITLE_LEN}
                placeholder={DEFAULT_TAB_TITLE}
                className="velo-input"
                value={prefs.tabTitle}
                onChange={(e) => patch({ tabTitle: e.target.value })}
              />
            </label>
          </div>

          <div
            className="velo-elevated px-2.5 py-1.5 flex items-center gap-2 text-[11px]"
            style={{ color: 'var(--velo-muted)' }}
          >
            <span className="shrink-0">Tab preview:</span>
            <img src="/icon-192.png" alt="" className="h-3.5 w-3.5 rounded-sm shrink-0" />
            <span className="truncate font-medium" style={{ color: 'var(--velo-text)' }}>
              {formatDocumentTitle({
                tabTitle: prefs.tabTitle,
                showSpeedInTitle: prefs.showSpeedInTitle,
                speedUnit: prefs.speedUnit,
                speedBps: 84_200_000,
                paused: false,
                queueLength: 0,
              })}
            </span>
          </div>

          <div className="flex flex-wrap gap-5 pt-1">
            <label className="flex items-center gap-2 cursor-pointer">
              <input
                type="checkbox"
                checked={prefs.showSpeedInTitle}
                onChange={(e) => patch({ showSpeedInTitle: e.target.checked })}
              />
              Show live speed in browser tab title
            </label>
            <label className="flex items-center gap-2 cursor-pointer">
              <input
                type="checkbox"
                checked={prefs.refreshGlow}
                onChange={(e) => patch({ refreshGlow: e.target.checked })}
              />
              Active throughput accent glow
            </label>
            <label className="flex items-center gap-2 cursor-pointer">
              <input
                type="checkbox"
                checked={prefs.desktopNotifications}
                onChange={async (e) => {
                  const want = e.target.checked;
                  if (want && 'Notification' in window && Notification.permission === 'default') {
                    const perm = await Notification.requestPermission();
                    if (perm !== 'granted') {
                      onToast('error', 'Browser notification permission denied');
                      return;
                    }
                  }
                  patch({ desktopNotifications: want });
                  if (want) onToast('success', 'Desktop notifications enabled');
                }}
              />
              Browser desktop notifications (completions, failures, encrypted archives)
            </label>
          </div>
          <div className="flex flex-wrap items-center gap-2 pt-1 text-[11px]" style={{ color: 'var(--velo-muted)' }}>
            <span className="velo-badge" style={{ backgroundColor: 'var(--velo-elevated)', color: 'var(--velo-accent)' }}>
              PWA Installable
            </span>
            <span>Use your browser&apos;s Install / Add to Home Screen option for standalone app mode.</span>
            {'Notification' in window && prefs.desktopNotifications && Notification.permission === 'granted' && (
              <button
                type="button"
                onClick={() =>
                  new Notification(resolveTabTitle(prefs.tabTitle), {
                    body: 'Desktop alerts are active for completed, failed, and passworded downloads.',
                    icon: '/icon.svg',
                  })
                }
                className="velo-btn !py-0.5 !px-2 !text-[11px]"
              >
                Test Alert
              </button>
            )}
          </div>
        </div>
      </div>

      {/* Modular Dashboard Widget Composer */}
      <div className="grid grid-cols-1 lg:grid-cols-12 gap-4">
        <div className="lg:col-span-7 velo-card p-4 space-y-3 text-xs">
          <h2 className="text-sm font-semibold">Dashboard Widgets (Order, Visibility & Span)</h2>
          <div className="space-y-2">
            {prefs.widgets.map((w, idx) => (
              <div key={w.id} className="velo-elevated px-3 py-2 flex items-center justify-between gap-2">
                <div className="flex items-center gap-2.5">
                  <button
                    onClick={() => {
                      const next = prefs.widgets.map((x) =>
                        x.id === w.id ? { ...x, visible: !x.visible } : x,
                      );
                      patch({ widgets: next });
                    }}
                    className="cursor-pointer opacity-80 hover:opacity-100"
                    title={w.visible ? 'Hide widget' : 'Show widget'}
                  >
                    {w.visible ? (
                      <Eye className="h-4 w-4" style={{ color: 'var(--velo-accent)' }} />
                    ) : (
                      <EyeOff className="h-4 w-4 opacity-40" />
                    )}
                  </button>
                  <span className={`font-medium ${!w.visible ? 'line-through opacity-45' : ''}`}>
                    {w.title}
                  </span>
                </div>
                <div className="flex items-center gap-1.5">
                  <select
                    className="velo-input !py-0.5 !px-1.5 !text-[11px]"
                    value={w.span}
                    onChange={(e) => {
                      const next = prefs.widgets.map((x) =>
                        x.id === w.id ? { ...x, span: Number(e.target.value) } : x,
                      );
                      patch({ widgets: next });
                    }}
                  >
                    <option value={4}>1/3 (4 cols)</option>
                    <option value={5}>5/12 cols</option>
                    <option value={6}>1/2 (6 cols)</option>
                    <option value={7}>7/12 cols</option>
                    <option value={8}>2/3 (8 cols)</option>
                    <option value={12}>Full (12 cols)</option>
                  </select>
                  <button
                    onClick={() => moveWidget(idx, -1)}
                    disabled={idx === 0}
                    className="velo-btn !p-1"
                  >
                    <ArrowUp className="h-3 w-3" />
                  </button>
                  <button
                    onClick={() => moveWidget(idx, 1)}
                    disabled={idx === prefs.widgets.length - 1}
                    className="velo-btn !p-1"
                  >
                    <ArrowDown className="h-3 w-3" />
                  </button>
                </div>
              </div>
            ))}
          </div>
        </div>

        <div className="lg:col-span-5 velo-card p-4 space-y-3 text-xs">
          <h2 className="text-sm font-semibold flex items-center gap-2">
            <Keyboard className="h-4 w-4" style={{ color: 'var(--velo-accent)' }} />
            Keyboard Shortcuts
          </h2>
          <div className="space-y-2">
            {[
              ['Ctrl + K / ⌘K', 'Open Command Palette'],
              ['A', 'Add NZB Modal'],
              ['P', 'Pause / Resume Global Queue'],
              ['L', 'Toggle Live Log Console'],
              ['G then D', 'Go to Dashboard'],
              ['G then Q', 'Go to Queue'],
              ['G then H', 'Go to History'],
              ['G then S', 'Go to Servers'],
              ['G then R', 'Go to Rules'],
              ['G then A', 'Go to Automation'],
              ['G then C', 'Go to Customize Studio'],
              ['G then ,', 'Go to Settings'],
            ].map(([keys, desc]) => (
              <div key={keys} className="flex items-center justify-between py-1 border-b last:border-0" style={{ borderColor: 'var(--velo-border)' }}>
                <span style={{ color: 'var(--velo-muted)' }}>{desc}</span>
                <kbd className="velo-elevated px-2 py-0.5 font-mono text-[10px]">{keys}</kbd>
              </div>
            ))}
          </div>
        </div>
      </div>
    </div>
  );
};
