import type { UiPreferences, WidgetConfig } from '../api/types';

export const DEFAULT_WIDGETS: WidgetConfig[] = [
  { id: 'kpi-strip', title: 'Live KPI Strip', visible: true, span: 12 },
  { id: 'throughput-chart', title: 'Throughput & Per-Server Graph', visible: true, span: 8 },
  { id: 'pipeline-status', title: 'Cache, Disk & Direct-Unpack', visible: true, span: 4 },
  { id: 'active-queue', title: 'Active Queue', visible: true, span: 8 },
  { id: 'server-matrix', title: 'Server Routing Matrix', visible: true, span: 4 },
  { id: 'recent-history', title: 'Recent History', visible: true, span: 7 },
  { id: 'storage-gauges', title: 'Storage & Engine Info', visible: true, span: 5 },
];

export interface ThemePreset {
  id: string;
  name: string;
  tagline: string;
  colors: Pick<
    UiPreferences,
    | 'accent'
    | 'accentSecondary'
    | 'bgBase'
    | 'bgSurface'
    | 'bgElevated'
    | 'textPrimary'
    | 'textMuted'
    | 'borderColor'
  >;
}

export const THEME_PRESETS: ThemePreset[] = [
  {
    id: 'obsidian-neon',
    name: 'Obsidian Neon',
    tagline: 'Deep space navy with electric cyan & indigo',
    colors: {
      accent: '#22d3ee',
      accentSecondary: '#818cf8',
      bgBase: '#070b14',
      bgSurface: '#0f1726',
      bgElevated: '#162136',
      textPrimary: '#f1f5f9',
      textMuted: '#8da0bc',
      borderColor: '#1e2c44',
    },
  },
  {
    id: 'midnight-amber',
    name: 'Midnight Amber',
    tagline: 'Warm obsidian studio with molten amber',
    colors: {
      accent: '#f59e0b',
      accentSecondary: '#fb923c',
      bgBase: '#0c0b09',
      bgSurface: '#161411',
      bgElevated: '#211d18',
      textPrimary: '#fafaf9',
      textMuted: '#a8a29e',
      borderColor: '#2e2923',
    },
  },
  {
    id: 'nordic-slate',
    name: 'Nordic Slate',
    tagline: 'Arctic slate steel with frost sky & teal',
    colors: {
      accent: '#38bdf8',
      accentSecondary: '#2dd4bf',
      bgBase: '#0d1522',
      bgSurface: '#142033',
      bgElevated: '#1c2b43',
      textPrimary: '#e2e8f0',
      textMuted: '#94a3b8',
      borderColor: '#253652',
    },
  },
  {
    id: 'terminal-emerald',
    name: 'Terminal Emerald',
    tagline: 'Low-glare console black with phosphor emerald',
    colors: {
      accent: '#10b981',
      accentSecondary: '#84cc16',
      bgBase: '#040907',
      bgSurface: '#0b1410',
      bgElevated: '#12201a',
      textPrimary: '#ecfdf5',
      textMuted: '#7ea896',
      borderColor: '#1a2f26',
    },
  },
  {
    id: 'crimson-forge',
    name: 'Crimson Forge',
    tagline: 'Volcanic graphite with rose & violet highlights',
    colors: {
      accent: '#f43f5e',
      accentSecondary: '#a78bfa',
      bgBase: '#0d090c',
      bgSurface: '#171016',
      bgElevated: '#221821',
      textPrimary: '#fdf2f8',
      textMuted: '#a896a4',
      borderColor: '#31232f',
    },
  },
  {
    id: 'daylight-crisp',
    name: 'Daylight Crisp',
    tagline: 'Clean high-contrast light dashboard',
    colors: {
      accent: '#0284c7',
      accentSecondary: '#4f46e5',
      bgBase: '#eef2f7',
      bgSurface: '#ffffff',
      bgElevated: '#f5f7fb',
      textPrimary: '#0f172a',
      textMuted: '#526074',
      borderColor: '#d7e0ec',
    },
  },
];

export const DEFAULT_UI_PREFS: UiPreferences = {
  preset: 'obsidian-neon',
  ...THEME_PRESETS[0].colors,
  radiusPx: 12,
  density: 'comfortable',
  chartStyle: 'area',
  sidebarStyle: 'expanded',
  fontFamily: 'inter',
  showSpeedInTitle: true,
  desktopNotifications: false,
  speedUnit: 'MB/s',
  refreshGlow: true,
  widgets: DEFAULT_WIDGETS,
};

const STORAGE_KEY = 'velonzb_ui_prefs_v1';

export function loadLocalUiPrefs(): UiPreferences {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (!raw) return DEFAULT_UI_PREFS;
    return mergeUiPrefs(JSON.parse(raw));
  } catch {
    return DEFAULT_UI_PREFS;
  }
}

export function saveLocalUiPrefs(prefs: UiPreferences) {
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(prefs));
  } catch {
    // ignore storage quota errors
  }
}

export function mergeUiPrefs(partial: Partial<UiPreferences> | null | undefined): UiPreferences {
  if (!partial || typeof partial !== 'object') return DEFAULT_UI_PREFS;
  const incomingWidgets = Array.isArray(partial.widgets) ? partial.widgets : DEFAULT_WIDGETS;
  const seen = new Set(incomingWidgets.map((w) => w.id));
  const mergedWidgets = [
    ...incomingWidgets.filter((w) => DEFAULT_WIDGETS.some((d) => d.id === w.id)),
    ...DEFAULT_WIDGETS.filter((d) => !seen.has(d.id)),
  ];
  return {
    ...DEFAULT_UI_PREFS,
    ...partial,
    widgets: mergedWidgets,
  };
}

export function applyUiPrefsToDom(prefs: UiPreferences) {
  const root = document.documentElement;
  root.style.setProperty('--velo-accent', prefs.accent);
  root.style.setProperty('--velo-accent-2', prefs.accentSecondary);
  root.style.setProperty('--velo-bg', prefs.bgBase);
  root.style.setProperty('--velo-surface', prefs.bgSurface);
  root.style.setProperty('--velo-elevated', prefs.bgElevated);
  root.style.setProperty('--velo-text', prefs.textPrimary);
  root.style.setProperty('--velo-muted', prefs.textMuted);
  root.style.setProperty('--velo-border', prefs.borderColor);
  root.style.setProperty('--velo-radius', `${prefs.radiusPx}px`);
  root.setAttribute('data-density', prefs.density);

  const font =
    prefs.fontFamily === 'mono'
      ? '"JetBrains Mono", "Fira Code", ui-monospace, SFMono-Regular, Menlo, monospace'
      : prefs.fontFamily === 'system'
        ? 'system-ui, -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif'
        : '"Inter", ui-sans-serif, system-ui, -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif';
  root.style.setProperty('--velo-font', font);
  const metaTheme = document.querySelector('meta[name="theme-color"]');
  if (metaTheme) {
    metaTheme.setAttribute('content', prefs.bgBase);
  }
}
