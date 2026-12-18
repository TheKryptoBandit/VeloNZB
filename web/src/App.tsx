import React, { useCallback, useEffect, useRef, useState } from 'react';
import {
  Activity,
  ArrowLeft,
  Clock,
  Command,
  Download,
  ExternalLink,
  FileUp,
  Filter,
  History as HistoryIcon,
  KeyRound,
  LogOut,
  Network,
  Palette,
  Pause,
  Pencil,
  Play,
  Plus,
  Server,
  Settings as SettingsIcon,
  Terminal,
  Wifi,
  WifiOff,
  Zap,
} from 'lucide-react';
import {
  api,
  getStoredApiKey,
  setActiveInstanceId,
  setStoredApiKey,
} from './api/client';
import type {
  AuthStatus,
  CategoryConfig,
  HistoryRecord,
  InstanceLiveStatus,
  JobView,
  LogEntry,
  PageId,
  ServerRuntimeStats,
  SystemInfo,
  TelemetrySnapshot,
  UiPreferences,
} from './api/types';
import { AddNzbModal } from './components/AddNzbModal';
import { CommandPalette } from './components/CommandPalette';
import { InstanceSwitcher } from './components/InstanceSwitcher';
import { LogDrawer } from './components/LogDrawer';
import { PasswordPromptHost, type PasswordPromptItem } from './components/PasswordPromptHost';
import { RenameTabModal } from './components/RenameTabModal';
import { ToastHost, type ToastItem } from './components/ToastHost';
import { Automation } from './pages/Automation';
import { Customize } from './pages/Customize';
import { Dashboard } from './pages/Dashboard';
import { Fleet } from './pages/Fleet';
import { History } from './pages/History';
import { Queue } from './pages/Queue';
import { Rules } from './pages/Rules';
import { Servers } from './pages/Servers';
import { Settings, type SettingsTab } from './pages/Settings';
import {
  applyUiPrefsToDom,
  DEFAULT_TAB_TITLE,
  formatDocumentTitle,
  loadLocalUiPrefs,
  mergeUiPrefs,
  resolveTabTitle,
  sanitizeTabTitle,
  saveLocalUiPrefs,
  THEME_PRESETS,
} from './store/theme';
import { formatSpeed } from './utils/format';

const NAV_ITEMS: { id: PageId; label: string; icon: React.ComponentType<{ className?: string }> }[] = [
  { id: 'dashboard', label: 'Dashboard', icon: Activity },
  { id: 'queue', label: 'Queue', icon: Download },
  { id: 'history', label: 'History', icon: HistoryIcon },
  { id: 'servers', label: 'Servers', icon: Server },
  { id: 'rules', label: 'Rules', icon: Filter },
  { id: 'automation', label: 'Automation', icon: Clock },
  { id: 'customize', label: 'Customize', icon: Palette },
  { id: 'settings', label: 'Settings', icon: SettingsIcon },
];

export const App: React.FC = () => {
  const [page, setPage] = useState<PageId>('dashboard');
  const [settingsTab, setSettingsTab] = useState<SettingsTab | undefined>(undefined);
  const [prefs, setPrefs] = useState<UiPreferences>(() => {
    const initial = loadLocalUiPrefs();
    applyUiPrefsToDom(initial);
    return initial;
  });
  const [authNeeded, setAuthNeeded] = useState(false);
  const [authStatus, setAuthStatus] = useState<AuthStatus | null>(null);
  const [loginMode, setLoginMode] = useState<'password' | 'apikey'>('password');
  const [loginUser, setLoginUser] = useState('admin');
  const [loginPass, setLoginPass] = useState('');
  const [loginError, setLoginError] = useState('');
  const [authInput, setAuthInput] = useState(getStoredApiKey());
  const [passwordPrompts, setPasswordPrompts] = useState<PasswordPromptItem[]>([]);
  const desktopNotifRef = useRef(prefs.desktopNotifications);
  desktopNotifRef.current = prefs.desktopNotifications;
  const tabTitleRef = useRef(prefs.tabTitle);
  tabTitleRef.current = prefs.tabTitle;

  const [wsConnected, setWsConnected] = useState(false);
  const [sysInfo, setSysInfo] = useState<SystemInfo | null>(null);
  const [telemetry, setTelemetry] = useState<TelemetrySnapshot | null>(null);
  const [telemetryHistory, setTelemetryHistory] = useState<TelemetrySnapshot[]>([]);
  const [queue, setQueue] = useState<JobView[]>([]);
  const [recentHistory, setRecentHistory] = useState<HistoryRecord[]>([]);
  const [historySignal, setHistorySignal] = useState(0);
  const [servers, setServers] = useState<ServerRuntimeStats[]>([]);
  const [categories, setCategories] = useState<CategoryConfig[]>([]);
  const [scripts, setScripts] = useState<string[]>([]);
  const [logs, setLogs] = useState<LogEntry[]>([]);
  const [siblings, setSiblings] = useState<InstanceLiveStatus[]>([]);
  const [activeInstanceId, setActiveInstanceIdState] = useState<string | null>(null);
  const activeInstanceRef = useRef<string | null>(null);
  const [localStats, setLocalStats] = useState<{
    speedBps: number;
    paused: boolean;
    queueCount: number;
    version: string;
    updateAvailable: string | null;
  }>({
    speedBps: 0,
    paused: false,
    queueCount: 0,
    version: '0.5.0',
    updateAvailable: null,
  });

  const [addOpen, setAddOpen] = useState(false);
  const [droppedFiles, setDroppedFiles] = useState<File[]>([]);
  const [globalDrag, setGlobalDrag] = useState(false);
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [renameOpen, setRenameOpen] = useState(false);
  const [logsOpen, setLogsOpen] = useState(false);
  const [toasts, setToasts] = useState<ToastItem[]>([]);
  const toastSeq = useRef(1);
  const saveUiTimer = useRef<number | null>(null);
  const pendingUiSaveRef = useRef(false);
  const lastLocalUiSaveRef = useRef(0);
  const loadedVersionRef = useRef<string | null>(null);
  const wsConnectedOnceRef = useRef(false);
  const chordRef = useRef<{ key: string; at: number } | null>(null);
  const closeRename = useCallback(() => setRenameOpen(false), []);

  const toast = useCallback((kind: ToastItem['kind'], message: string) => {
    const id = toastSeq.current++;
    setToasts((prev) => [...prev.slice(-4), { id, kind, message }]);
    window.setTimeout(() => {
      setToasts((prev) => prev.filter((t) => t.id !== id));
    }, 4200);
  }, []);

  const updatePrefs = useCallback((next: UiPreferences, immediate = false) => {
    setPrefs(next);
    setAuthStatus((prev) => (prev ? { ...prev, tab_title: sanitizeTabTitle(next.tabTitle) } : prev));
    applyUiPrefsToDom(next);
    saveLocalUiPrefs(next);
    if (saveUiTimer.current) {
      window.clearTimeout(saveUiTimer.current);
      saveUiTimer.current = null;
    }
    const flush = () => {
      lastLocalUiSaveRef.current = Date.now();
      pendingUiSaveRef.current = false;
      api
        .saveUi(next)
        .catch(() => {})
        .finally(() => {
          lastLocalUiSaveRef.current = Date.now();
        });
    };
    if (immediate) {
      flush();
    } else {
      pendingUiSaveRef.current = true;
      saveUiTimer.current = window.setTimeout(flush, 350);
    }
  }, []);

  const applyPreset = useCallback(
    (presetId: string) => {
      const p = THEME_PRESETS.find((t) => t.id === presetId);
      if (!p) return;
      updatePrefs({ ...prefs, preset: p.id, ...p.colors });
      toast('info', `Switched theme to ${p.name}`);
    },
    [prefs, updatePrefs, toast],
  );

  const hydrateActiveInstance = useCallback(async (expectedInstanceId: string | null) => {
    const [info, th, q, hist, srv, cats, sc, lg] = await Promise.all([
      api.systemInfo(),
      api.systemTelemetry(),
      api.getQueue(),
      api.getHistory({ limit: 8 }),
      api.getServers(),
      api.getCategories(),
      api.systemScripts(),
      api.systemLogs(250),
    ]);
    if (activeInstanceRef.current !== expectedInstanceId) return;
    setSysInfo(info);
    setTelemetryHistory(th);
    const latestTel = th.length > 0 ? th[th.length - 1] : null;
    setTelemetry(latestTel);
    setQueue(q.jobs);
    setRecentHistory(hist.items);
    setServers(srv.stats);
    setCategories(cats);
    setScripts(sc);
    setLogs(lg);
    if (expectedInstanceId === null) {
      setLocalStats({
        speedBps: latestTel?.speed_bps ?? 0,
        paused: latestTel?.paused ?? info.paused ?? false,
        queueCount: q.jobs.length,
        version: info.version || '0.5.0',
        updateAvailable: info.update_available ?? null,
      });
    }
  }, []);

  const hydrate = useCallback(async () => {
    try {
      const aStat = await api.authStatus().catch(() => null);
      if (aStat) {
        setAuthStatus(aStat);
        if (aStat.username_hint) setLoginUser(aStat.username_hint);
        if (!aStat.password_login_enabled) setLoginMode('apikey');
        if (aStat.require_auth && !aStat.authenticated) {
          setAuthNeeded(true);
          return;
        }
      }
      const targetId = activeInstanceRef.current;
      const [localInfo, remoteUi, sibStatus] = await Promise.all([
        api.localSystemInfo(),
        api.getUi(),
        api.getInstancesStatus().catch(() => [] as InstanceLiveStatus[]),
      ]);
      setAuthNeeded(false);
      if (!loadedVersionRef.current && localInfo.version) {
        loadedVersionRef.current = localInfo.version;
      }
      setLocalStats((prev) => ({
        ...prev,
        version: localInfo.version || prev.version,
        paused: localInfo.paused,
        updateAvailable: localInfo.update_available ?? null,
      }));
      setSiblings(sibStatus);
      if (remoteUi && Object.keys(remoteUi).length > 0) {
        const merged = mergeUiPrefs(remoteUi);
        setPrefs(merged);
        applyUiPrefsToDom(merged);
        saveLocalUiPrefs(merged);
      }
      await hydrateActiveInstance(targetId);
    } catch (e) {
      if (e instanceof Error && e.message === 'UNAUTHORIZED') {
        setAuthNeeded(true);
      }
    }
  }, [hydrateActiveInstance]);

  const selectInstance = useCallback(
    (nextId: string | null, targetPage?: PageId) => {
      const normalized = nextId && nextId !== 'self' ? nextId : null;
      const changed = normalized !== activeInstanceRef.current;
      if (changed) {
        activeInstanceRef.current = normalized;
        setActiveInstanceId(normalized);
        setActiveInstanceIdState(normalized);
        setTelemetry(null);
        setTelemetryHistory([]);
        setQueue([]);
        setRecentHistory([]);
        setServers([]);
        setLogs([]);
        setPasswordPrompts([]);
        setHistorySignal((n) => n + 1);
        hydrateActiveInstance(normalized).catch((e) => {
          toast('error', e instanceof Error ? e.message : 'Failed loading sibling instance');
        });
      }
      if (targetPage) {
        setPage(targetPage);
      } else {
        setPage((cur) => (cur === 'fleet' ? 'dashboard' : cur));
      }
    },
    [hydrateActiveInstance, toast],
  );

  const refreshFleet = useCallback(async () => {
    try {
      const st = await api.getInstancesStatus();
      setSiblings(st);
    } catch {
      // ignore transient errors
    }
  }, []);

  const refreshMeta = useCallback(async () => {
    try {
      const shouldSyncUi =
        !pendingUiSaveRef.current && Date.now() - lastLocalUiSaveRef.current > 1500;
      const [cats, sc, info, remoteUi, sibStatus] = await Promise.all([
        api.getCategories(),
        api.systemScripts(),
        api.systemInfo(),
        shouldSyncUi ? api.getUi().catch(() => null) : Promise.resolve(null),
        api.getInstancesStatus().catch(() => null),
      ]);
      setCategories(cats);
      setScripts(sc);
      setSysInfo(info);
      if (sibStatus) setSiblings(sibStatus);
      if (remoteUi && Object.keys(remoteUi).length > 0 && !pendingUiSaveRef.current) {
        const merged = mergeUiPrefs(remoteUi);
        setPrefs(merged);
        applyUiPrefsToDom(merged);
        saveLocalUiPrefs(merged);
      }
    } catch {
      // ignore transient errors
    }
  }, []);

  const refreshQueue = useCallback(async () => {
    try {
      const q = await api.getQueue();
      setQueue(q.jobs);
      if (typeof q.prioritize_episodes_by_season_order === 'boolean') {
        const enabled = q.prioritize_episodes_by_season_order;
        setSysInfo((prev) =>
          prev && prev.prioritize_episodes_by_season_order !== enabled
            ? { ...prev, prioritize_episodes_by_season_order: enabled }
            : prev,
        );
      }
    } catch {
      // ignore
    }
  }, []);

  const toggleSeasonOrder = useCallback(async () => {
    const next = !(sysInfo?.prioritize_episodes_by_season_order ?? false);
    try {
      await api.setSeasonOrder(next);
      setSysInfo((prev) =>
        prev ? { ...prev, prioritize_episodes_by_season_order: next } : prev,
      );
      await refreshQueue();
      toast(
        'info',
        next
          ? 'Season Order ON — prioritizing earlier episodes (S01E01 → S01E02) per show'
          : 'Season Order OFF — using standard queue order',
      );
    } catch (e) {
      toast('error', e instanceof Error ? e.message : 'Failed updating season order');
    }
  }, [sysInfo?.prioritize_episodes_by_season_order, refreshQueue, toast]);

  const sortByEpisode = useCallback(async () => {
    try {
      await api.sortQueue('episode', false);
      await refreshQueue();
      toast('info', 'Sorted queue by season & episode order (S01E01 → ...)');
    } catch (e) {
      toast('error', e instanceof Error ? e.message : 'Failed sorting queue');
    }
  }, [refreshQueue, toast]);

  useEffect(() => {
    hydrate();
  }, [hydrate]);

  // Periodically refresh linked sibling instance speeds & queue counts when fleet is configured
  const hasSiblings = siblings.length > 0;
  useEffect(() => {
    if (authNeeded || !hasSiblings) return;
    const id = window.setInterval(() => {
      refreshFleet();
    }, 10000);
    return () => window.clearInterval(id);
  }, [authNeeded, hasSiblings, refreshFleet]);

  // Live polling when controlling a remote sibling instance in-tab via Fleet Proxy
  useEffect(() => {
    if (authNeeded || !activeInstanceId || page === 'fleet') return;
    let alive = true;
    let inFlight = false;
    let tick = 0;

    const poll = async () => {
      if (!alive || inFlight || activeInstanceRef.current !== activeInstanceId) return;
      inFlight = true;
      tick++;
      try {
        const [latestArr, q, srv] = await Promise.all([
          api.systemTelemetryLatest(),
          api.getQueue(),
          api.getServers(),
        ]);
        if (!alive || activeInstanceRef.current !== activeInstanceId) return;
        const snap = latestArr.length > 0 ? latestArr[latestArr.length - 1] : null;
        if (snap) {
          setTelemetry(snap);
          setTelemetryHistory((prev) => {
            if (prev.length > 0 && prev[prev.length - 1].timestamp === snap.timestamp) {
              return [...prev.slice(0, -1), snap];
            }
            return [...prev.slice(-299), snap];
          });
        }
        setQueue(q.jobs);
        setServers(srv.stats);
        if (tick % 4 === 0 || logsOpen) {
          const [info, hist, lg] = await Promise.all([
            api.systemInfo().catch(() => null),
            api.getHistory({ limit: 8 }).catch(() => null),
            logsOpen ? api.systemLogs(250).catch(() => null) : Promise.resolve(null),
          ]);
          if (!alive || activeInstanceRef.current !== activeInstanceId) return;
          if (info) setSysInfo(info);
          if (hist) setRecentHistory(hist.items);
          if (lg) setLogs(lg);
        }
      } catch {
        // transient sibling poll failure
      } finally {
        inFlight = false;
      }
    };

    const timer = window.setInterval(poll, 1500);
    return () => {
      alive = false;
      window.clearInterval(timer);
    };
  }, [authNeeded, activeInstanceId, page, logsOpen]);

  // Resilient WebSocket telemetry stream
  useEffect(() => {
    if (authNeeded) return;
    let alive = true;
    let retryMs = 800;
    let ws: WebSocket | null = null;
    let timer: number | null = null;

    const connect = () => {
      if (!alive) return;
      const proto = window.location.protocol === 'https:' ? 'wss:' : 'ws:';
      const key = getStoredApiKey();
      const qs = key ? `?apikey=${encodeURIComponent(key)}` : '';
      ws = new WebSocket(`${proto}//${window.location.host}/api/v1/ws${qs}`);

      ws.onopen = () => {
        setWsConnected(true);
        retryMs = 800;
        if (wsConnectedOnceRef.current) {
          api
            .localSystemInfo()
            .then((info) => {
              if (
                loadedVersionRef.current &&
                info.version &&
                info.version !== loadedVersionRef.current
              ) {
                const key = 'velonzb_auto_reloaded_ver';
                if (sessionStorage.getItem(key) !== info.version) {
                  sessionStorage.setItem(key, info.version);
                  window.location.reload();
                  return;
                }
              }
              setLocalStats((prev) => ({
                ...prev,
                version: info.version || prev.version,
                paused: info.paused,
                updateAvailable: info.update_available ?? null,
              }));
              if (activeInstanceRef.current === null) {
                setSysInfo(info);
              }
              hydrate();
            })
            .catch(() => {});
        } else {
          wsConnectedOnceRef.current = true;
        }
      };

      ws.onmessage = (ev) => {
        try {
          const msg = JSON.parse(ev.data) as { type: string; data: unknown };
          const viewingLocal = activeInstanceRef.current === null;
          switch (msg.type) {
            case 'telemetry': {
              const snap = msg.data as TelemetrySnapshot;
              setLocalStats((prev) => ({
                ...prev,
                speedBps: snap.speed_bps,
                paused: snap.paused,
                queueCount: snap.queue_count,
              }));
              if (viewingLocal) {
                setTelemetry(snap);
                setTelemetryHistory((prev) => [...prev.slice(-299), snap]);
              }
              break;
            }
            case 'queue_snapshot': {
              const jobs = msg.data as JobView[];
              setLocalStats((prev) => ({ ...prev, queueCount: jobs.length }));
              if (viewingLocal) setQueue(jobs);
              break;
            }
            case 'job_updated': {
              if (!viewingLocal) break;
              const job = msg.data as JobView;
              setQueue((prev) => {
                const idx = prev.findIndex((x) => x.id === job.id);
                if (idx === -1) return [...prev, job];
                const next = [...prev];
                next[idx] = job;
                return next;
              });
              break;
            }
            case 'job_removed': {
              if (!viewingLocal) break;
              const { id } = msg.data as { id: string };
              setQueue((prev) => prev.filter((x) => x.id !== id));
              break;
            }
            case 'history_added': {
              const rec = msg.data as HistoryRecord;
              if (viewingLocal) {
                setRecentHistory((prev) => [rec, ...prev.filter((x) => x.id !== rec.id)].slice(0, 12));
                setHistorySignal((n) => n + 1);
                setPasswordPrompts((prev) => prev.filter((p) => p.job_id !== rec.id));
                api.localSystemInfo().then((info) => {
                  if (activeInstanceRef.current === null) setSysInfo(info);
                  setLocalStats((prev) => ({
                    ...prev,
                    updateAvailable: info.update_available ?? null,
                  }));
                }).catch(() => {});
              }
              if (
                desktopNotifRef.current &&
                'Notification' in window &&
                Notification.permission === 'granted' &&
                document.hidden
              ) {
                const customLabel = sanitizeTabTitle(tabTitleRef.current);
                const baseNotifTitle =
                  rec.status === 'completed' ? 'Download Completed' : 'Download Failed';
                new Notification(
                  customLabel ? `${customLabel} — ${baseNotifTitle}` : baseNotifTitle,
                  {
                    body:
                      rec.status === 'completed'
                        ? `${rec.name} (${rec.category})`
                        : `${rec.name}: ${rec.error_message || 'Failed'}`,
                    icon: '/icon.svg',
                  },
                );
              }
              break;
            }
            case 'password_required': {
              const item = msg.data as PasswordPromptItem;
              if (viewingLocal) {
                setPasswordPrompts((prev) =>
                  prev.some((x) => x.job_id === item.job_id) ? prev : [...prev, item],
                );
              }
              if (
                desktopNotifRef.current &&
                'Notification' in window &&
                Notification.permission === 'granted'
              ) {
                const customLabel = sanitizeTabTitle(tabTitleRef.current);
                new Notification(
                  customLabel
                    ? `${customLabel} — Archive Password Required`
                    : 'Archive Password Required',
                  {
                    body: `${item.job_name} (${item.format}) needs a password to extract.`,
                    icon: '/icon.svg',
                  },
                );
              }
              break;
            }
            case 'servers_updated':
              if (viewingLocal) setServers(msg.data as ServerRuntimeStats[]);
              break;
            case 'log': {
              if (!viewingLocal) break;
              const entry = msg.data as LogEntry;
              setLogs((prev) => [...prev.slice(-499), entry]);
              break;
            }
            case 'config_updated':
              refreshMeta();
              break;
          }
        } catch {
          // ignore malformed frame
        }
      };

      ws.onclose = () => {
        setWsConnected(false);
        if (alive) {
          timer = window.setTimeout(() => {
            retryMs = Math.min(8000, Math.round(retryMs * 1.6));
            connect();
          }, retryMs);
        }
      };
    };

    connect();
    return () => {
      alive = false;
      if (timer) window.clearTimeout(timer);
      ws?.close();
    };
  }, [authNeeded, hydrate, refreshMeta]);

  // Dynamic browser tab title with live throughput & custom instance name
  useEffect(() => {
    if (authNeeded) {
      document.title = resolveTabTitle(authStatus?.tab_title ?? prefs.tabTitle);
      return;
    }
    document.title = formatDocumentTitle({
      tabTitle: prefs.tabTitle,
      showSpeedInTitle: prefs.showSpeedInTitle,
      speedUnit: prefs.speedUnit,
      speedBps: telemetry?.speed_bps ?? 0,
      paused: Boolean(telemetry?.paused),
      queueLength: queue.length,
    });
  }, [
    authNeeded,
    authStatus?.tab_title,
    prefs.tabTitle,
    prefs.showSpeedInTitle,
    prefs.speedUnit,
    telemetry?.speed_bps,
    telemetry?.paused,
    queue.length,
  ]);

  // Global keyboard shortcuts & Ctrl+K command palette
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') {
        e.preventDefault();
        setPaletteOpen((v) => !v);
        return;
      }
      const tag = (e.target as HTMLElement)?.tagName;
      if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT') return;
      if (e.ctrlKey || e.metaKey || e.altKey) return;

      const k = e.key.toLowerCase();
      if (chordRef.current && chordRef.current.key === 'g' && Date.now() - chordRef.current.at < 900) {
        chordRef.current = null;
        const map: Record<string, PageId> = {
          ...(siblings.length > 0 ? { f: 'fleet' as PageId } : {}),
          d: 'dashboard',
          q: 'queue',
          h: 'history',
          s: 'servers',
          r: 'rules',
          a: 'automation',
          c: 'customize',
          ',': 'settings',
        };
        if (map[k]) {
          e.preventDefault();
          setPage(map[k]);
          return;
        }
      }

      if (k === 'g') {
        chordRef.current = { key: 'g', at: Date.now() };
      } else if (k === 'a') {
        e.preventDefault();
        setAddOpen(true);
      } else if (k === 'p') {
        e.preventDefault();
        if (telemetry?.paused) api.resumeAll();
        else api.pauseAll();
      } else if (k === 'l') {
        e.preventDefault();
        setLogsOpen((v) => !v);
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [telemetry?.paused, siblings.length]);

  // Global drag-and-drop NZB files anywhere on viewport
  useEffect(() => {
    let depth = 0;
    const onEnter = (e: DragEvent) => {
      if (e.dataTransfer?.types?.includes('Files')) {
        depth++;
        setGlobalDrag(true);
      }
    };
    const onLeave = () => {
      depth = Math.max(0, depth - 1);
      if (depth === 0) setGlobalDrag(false);
    };
    const onOver = (e: DragEvent) => {
      if (e.dataTransfer?.types?.includes('Files')) e.preventDefault();
    };
    const onDrop = (e: DragEvent) => {
      depth = 0;
      setGlobalDrag(false);
      const files = Array.from(e.dataTransfer?.files || []).filter(
        (f) => f.name.toLowerCase().endsWith('.nzb') || f.name.toLowerCase().endsWith('.nzb.gz'),
      );
      if (files.length > 0) {
        e.preventDefault();
        setDroppedFiles(files);
        setAddOpen(true);
      }
    };
    window.addEventListener('dragenter', onEnter);
    window.addEventListener('dragleave', onLeave);
    window.addEventListener('dragover', onOver);
    window.addEventListener('drop', onDrop);
    return () => {
      window.removeEventListener('dragenter', onEnter);
      window.removeEventListener('dragleave', onLeave);
      window.removeEventListener('dragover', onOver);
      window.removeEventListener('drop', onDrop);
    };
  }, []);

  if (authNeeded) {
    const hasPw = authStatus?.password_login_enabled ?? false;
    const loginTitle = resolveTabTitle(authStatus?.tab_title ?? prefs.tabTitle);
    const submitLogin = async (e: React.FormEvent) => {
      e.preventDefault();
      setLoginError('');
      try {
        if (hasPw && loginMode === 'password') {
          await api.authLogin({ username: loginUser, password: loginPass });
          setLoginPass('');
        } else {
          setStoredApiKey(authInput);
          await api.authLogin({ api_key: authInput });
        }
        await hydrate();
      } catch {
        setLoginError('Invalid credentials. Check your username/password or API key.');
      }
    };
    return (
      <div className="min-h-screen flex items-center justify-center p-4">
        <form onSubmit={submitLogin} className="velo-card w-full max-w-sm p-6 space-y-4 shadow-2xl">
          <div className="flex items-center gap-2.5">
            <img
              src="/icon-192.png"
              alt={loginTitle}
              className="h-10 w-10 rounded-xl shrink-0 shadow-lg ring-1 ring-white/15"
            />
            <div className="min-w-0">
              <h1 className="font-bold text-lg truncate">Sign in to {loginTitle}</h1>
              <p className="text-xs" style={{ color: 'var(--velo-muted)' }}>
                {hasPw ? 'Account password or API key' : 'Enter your API key from config.toml'}
              </p>
            </div>
          </div>

          {hasPw && (
            <div className="grid grid-cols-2 gap-1.5">
              <button
                type="button"
                onClick={() => setLoginMode('password')}
                className={`velo-btn !py-1.5 !text-xs ${loginMode === 'password' ? 'velo-btn-primary' : ''}`}
              >
                Account
              </button>
              <button
                type="button"
                onClick={() => setLoginMode('apikey')}
                className={`velo-btn !py-1.5 !text-xs ${loginMode === 'apikey' ? 'velo-btn-primary' : ''}`}
              >
                API Key
              </button>
            </div>
          )}

          {hasPw && loginMode === 'password' ? (
            <div className="space-y-2.5">
              <input
                type="text"
                required
                autoComplete="username"
                placeholder="Username"
                className="velo-input w-full"
                value={loginUser}
                onChange={(e) => setLoginUser(e.target.value)}
              />
              <input
                type="password"
                required
                autoComplete="current-password"
                placeholder="Password"
                className="velo-input w-full"
                value={loginPass}
                onChange={(e) => setLoginPass(e.target.value)}
              />
            </div>
          ) : (
            <input
              type="password"
              required
              placeholder="API Key"
              className="velo-input w-full font-mono"
              value={authInput}
              onChange={(e) => setAuthInput(e.target.value)}
            />
          )}

          {loginError && <div className="text-xs text-rose-400">{loginError}</div>}

          <button type="submit" className="velo-btn velo-btn-primary w-full">
            Sign In
          </button>
        </form>
      </div>
    );
  }

  const paused = telemetry?.paused ?? sysInfo?.paused ?? false;
  const seasonOrder = sysInfo?.prioritize_episodes_by_season_order ?? false;
  const speedBps = telemetry?.speed_bps ?? 0;
  const isTopNav = prefs.sidebarStyle === 'top';
  const isRail = prefs.sidebarStyle === 'rail';
  const customTabTitle = sanitizeTabTitle(prefs.tabTitle);
  const effectiveTitle = resolveTabTitle(prefs.tabTitle);
  const activeSibling = activeInstanceId
    ? siblings.find((s) => s.id === activeInstanceId) || null
    : null;
  const activeInstanceName = activeSibling
    ? activeSibling.tab_title || activeSibling.name
    : effectiveTitle;
  const navItems =
    siblings.length > 0
      ? [{ id: 'fleet' as PageId, label: 'Fleet', icon: Network }, ...NAV_ITEMS]
      : NAV_ITEMS;
  const fleetOnlineCount = 1 + siblings.filter((s) => s.online).length;
  const fleetTotalCount = 1 + siblings.length;
  const fleetHasUpdate =
    Boolean(localStats.updateAvailable) || siblings.some((s) => s.online && Boolean(s.update_available));

  const brand = (
    <div className="group flex items-center gap-2.5 px-1 min-w-0 max-w-[220px]">
      <button
        type="button"
        onClick={() => setRenameOpen(true)}
        title={`${effectiveTitle} — Click to rename tab`}
        aria-label="Rename browser tab"
        className="shrink-0 rounded-lg focus:outline-none focus:ring-2 cursor-pointer"
        style={{ outlineColor: 'var(--velo-accent)' }}
      >
        <img
          src="/icon-192.png"
          alt={effectiveTitle}
          className="h-8 w-8 rounded-lg shadow ring-1 ring-white/15"
        />
      </button>
      {(!isRail || isTopNav) && (
        <div className="leading-tight min-w-0 flex-1">
          <div className="font-bold tracking-tight text-sm flex items-center gap-1.5 min-w-0">
            <span className="truncate" title={effectiveTitle}>
              {effectiveTitle}
            </span>
            <span className="text-[10px] font-mono opacity-55 shrink-0">
              v{localStats.version || sysInfo?.version || '0.5.0'}
            </span>
            <button
              type="button"
              onClick={() => setRenameOpen(true)}
              title="Rename browser tab / instance"
              aria-label="Rename browser tab"
              className="opacity-0 group-hover:opacity-70 hover:!opacity-100 focus:opacity-100 transition-opacity p-0.5 rounded shrink-0 cursor-pointer"
              style={{ color: 'var(--velo-muted)' }}
            >
              <Pencil className="h-3 w-3" />
            </button>
          </div>
          <div className="text-[10px] truncate" style={{ color: 'var(--velo-muted)' }}>
            {customTabTitle ? `${DEFAULT_TAB_TITLE} · SIMD Usenet Engine` : 'SIMD Usenet Engine'}
          </div>
        </div>
      )}
    </div>
  );

  return (
    <div className={`min-h-screen flex ${isTopNav ? 'flex-col' : 'flex-row'}`}>
      {/* Sidebar navigation (expanded or compact icon rail) */}
      {!isTopNav && (
        <aside
          className={`hidden md:flex flex-col border-r shrink-0 sticky top-0 h-screen transition-all ${
            isRail ? 'w-16 items-center px-2 py-3' : 'w-56 px-3 py-4'
          }`}
          style={{ backgroundColor: 'var(--velo-surface)', borderColor: 'var(--velo-border)' }}
        >
          <div className="mb-5">{brand}</div>

          <nav className="flex-1 space-y-1 w-full">
            {navItems.map(({ id, label, icon: Icon }) => {
              const active = page === id;
              return (
                <button
                  key={id}
                  onClick={() => setPage(id)}
                  title={isRail ? label : undefined}
                  className={`relative w-full flex items-center gap-2.5 rounded-lg text-sm font-medium transition-all cursor-pointer ${
                    isRail ? 'justify-center p-2.5' : 'px-3 py-2'
                  }`}
                  style={{
                    backgroundColor: active
                      ? 'color-mix(in srgb, var(--velo-accent) 14%, transparent)'
                      : 'transparent',
                    color: active ? 'var(--velo-accent)' : 'var(--velo-muted)',
                    border: active
                      ? '1px solid color-mix(in srgb, var(--velo-accent) 30%, transparent)'
                      : '1px solid transparent',
                  }}
                >
                  <Icon className="h-4 w-4 shrink-0" />
                  {!isRail && <span className="truncate">{label}</span>}
                  {!isRail && id === 'fleet' && (
                    <span
                      className="ml-auto velo-badge !text-[10px] !py-0 tabular-nums"
                      style={{
                        backgroundColor: 'var(--velo-elevated)',
                        color: fleetHasUpdate ? '#34d399' : 'var(--velo-accent)',
                      }}
                    >
                      {fleetOnlineCount}/{fleetTotalCount}
                    </span>
                  )}
                  {isRail && id === 'fleet' && fleetHasUpdate && (
                    <span className="absolute top-1.5 right-1.5 h-2 w-2 rounded-full bg-emerald-400" />
                  )}
                  {!isRail && id === 'queue' && queue.length > 0 && (
                    <span
                      className="ml-auto velo-badge !text-[10px] !py-0"
                      style={{ backgroundColor: 'var(--velo-elevated)', color: 'var(--velo-accent)' }}
                    >
                      {queue.length}
                    </span>
                  )}
                  {id === 'settings' && sysInfo?.update_available && (
                    isRail ? (
                      <span
                        className="absolute top-1.5 right-1.5 h-2 w-2 rounded-full bg-emerald-400"
                        title={`Update available: v${sysInfo.update_available}`}
                      />
                    ) : (
                      <span
                        onClick={(e) => {
                          e.stopPropagation();
                          setSettingsTab('updates');
                          setPage('settings');
                        }}
                        title={`Update available: v${sysInfo.update_available}`}
                        className="ml-auto velo-badge !text-[10px] !py-0 bg-emerald-500/20 text-emerald-300"
                      >
                        v{sysInfo.update_available}
                      </span>
                    )
                  )}
                </button>
              );
            })}
          </nav>

          <div
            className={`pt-3 border-t w-full space-y-2 ${isRail ? 'flex flex-col items-center' : ''}`}
            style={{ borderColor: 'var(--velo-border)' }}
          >
            {!isRail && (
              <div className="velo-elevated p-2.5 text-[11px] space-y-1">
                <div className="flex items-center justify-between">
                  <span style={{ color: 'var(--velo-muted)' }}>Stream</span>
                  <span className="flex items-center gap-1 font-medium">
                    {activeSibling ? (
                      <>
                        <Network className="h-3 w-3 text-sky-400" />
                        <span className="text-sky-400">Proxy</span>
                      </>
                    ) : wsConnected ? (
                      <>
                        <Wifi className="h-3 w-3 text-emerald-400" />
                        <span className="text-emerald-400">Live</span>
                      </>
                    ) : (
                      <>
                        <WifiOff className="h-3 w-3 text-amber-400 animate-pulse-soft" />
                        <span className="text-amber-400">Reconnecting</span>
                      </>
                    )}
                  </span>
                </div>
                <div className="flex items-center justify-between tabular-nums">
                  <span style={{ color: 'var(--velo-muted)' }}>Speed</span>
                  <strong style={{ color: 'var(--velo-accent)' }}>
                    {formatSpeed(speedBps, prefs.speedUnit)}
                  </strong>
                </div>
              </div>
            )}
            <button
              onClick={() => setLogsOpen((v) => !v)}
              title="Live Console (L)"
              className={`velo-btn !text-xs ${isRail ? '!p-2' : 'w-full'}`}
            >
              <Terminal className="h-3.5 w-3.5" />
              {!isRail && 'Live Console'}
            </button>
          </div>
        </aside>
      )}

      {/* Main Content Shell */}
      <div className="flex-1 flex flex-col min-w-0">
        <header
          className="sticky top-0 z-30 border-b px-4 py-2.5 flex flex-wrap items-center justify-between gap-2 backdrop-blur"
          style={{
            backgroundColor: 'color-mix(in srgb, var(--velo-surface) 90%, transparent)',
            borderColor: 'var(--velo-border)',
          }}
        >
          <div className="flex items-center gap-3">
            <div className={isTopNav ? 'block' : 'md:hidden'}>{brand}</div>
            {isTopNav && (
              <nav className="hidden lg:flex items-center gap-1 ml-2">
                {navItems.map(({ id, label, icon: Icon }) => {
                  const active = page === id;
                  return (
                    <button
                      key={id}
                      onClick={() => setPage(id)}
                      className="flex items-center gap-1.5 px-2.5 py-1.5 rounded-lg text-xs font-medium cursor-pointer"
                      style={{
                        backgroundColor: active ? 'var(--velo-elevated)' : 'transparent',
                        color: active ? 'var(--velo-accent)' : 'var(--velo-muted)',
                      }}
                    >
                      <Icon className="h-3.5 w-3.5" /> {label}
                      {id === 'settings' && sysInfo?.update_available && (
                        <span
                          className="h-2 w-2 rounded-full bg-emerald-400"
                          title={`Update available: v${sysInfo.update_available}`}
                        />
                      )}
                    </button>
                  );
                })}
              </nav>
            )}
            <button
              onClick={() => setPaletteOpen(true)}
              className="velo-btn !py-1.5 !px-3 !text-xs hidden sm:inline-flex"
              style={{ color: 'var(--velo-muted)' }}
            >
              <Command className="h-3.5 w-3.5" />
              <span>Quick Actions...</span>
              <kbd className="ml-2 font-mono text-[10px] opacity-60">Ctrl K</kbd>
            </button>
            <InstanceSwitcher
              localName={effectiveTitle}
              localVersion={localStats.version || '0.5.0'}
              localSpeedBps={localStats.speedBps}
              localPaused={localStats.paused}
              localQueueCount={localStats.queueCount}
              localUpdateAvailable={localStats.updateAvailable}
              activeInstanceId={activeInstanceId}
              onFleetPage={page === 'fleet'}
              siblings={siblings}
              speedUnit={prefs.speedUnit}
              onOpenFleetDashboard={() => setPage('fleet')}
              onSelectInstance={(id) => selectInstance(id)}
              onRefreshFleet={refreshFleet}
              onManageInstances={() => {
                setSettingsTab('instances');
                selectInstance(null, 'settings');
              }}
              onToast={toast}
            />
          </div>

          <div className="flex items-center gap-2">
            <div
              className="hidden sm:flex items-center gap-2 px-3 py-1.5 rounded-lg text-xs tabular-nums border"
              style={{ backgroundColor: 'var(--velo-bg)', borderColor: 'var(--velo-border)' }}
            >
              <span
                className="h-2 w-2 rounded-full"
                style={{
                  backgroundColor: paused ? '#f59e0b' : speedBps > 0 ? 'var(--velo-accent)' : '#10b981',
                }}
              />
              <span className="font-semibold">
                {paused ? 'Paused' : formatSpeed(speedBps, prefs.speedUnit)}
              </span>
              <span className="opacity-45">|</span>
              <span style={{ color: 'var(--velo-muted)' }}>
                {telemetry?.active_connections ?? 0}/{telemetry?.total_connections ?? 0} conn
              </span>
            </div>

            <button
              onClick={() => (paused ? api.resumeAll() : api.pauseAll())}
              className="velo-btn !py-1.5 !px-2.5 !text-xs"
              title="Toggle global pause (P)"
            >
              {paused ? (
                <Play className="h-3.5 w-3.5 text-emerald-400" />
              ) : (
                <Pause className="h-3.5 w-3.5 text-amber-400" />
              )}
              <span className="hidden sm:inline">{paused ? 'Resume' : 'Pause'}</span>
            </button>

            {isTopNav && (
              <button
                onClick={() => setLogsOpen((v) => !v)}
                className="velo-btn !py-1.5 !px-2.5 !text-xs"
                title="Live Console (L)"
              >
                <Terminal className="h-3.5 w-3.5" />
              </button>
            )}

            <button
              onClick={() => {
                setDroppedFiles([]);
                setAddOpen(true);
              }}
              className="velo-btn velo-btn-primary !py-1.5 !px-3 !text-xs"
            >
              <Plus className="h-3.5 w-3.5" /> Add NZB
            </button>

            {authStatus?.require_auth && authStatus.user && authStatus.method !== 'proxy_header' && (
              <button
                onClick={async () => {
                  await api.authLogout().catch(() => {});
                  setStoredApiKey('');
                  setAuthInput('');
                  setAuthNeeded(true);
                }}
                title={`Signed in as ${authStatus.user} — Sign out`}
                className="velo-btn !py-1.5 !px-2 !text-xs"
              >
                <LogOut className="h-3.5 w-3.5" />
              </button>
            )}
          </div>

          {/* Mobile navigation strip */}
          <nav className="flex md:hidden w-full overflow-x-auto gap-1 pt-1 pb-0.5">
            {navItems.map(({ id, label, icon: Icon }) => (
              <button
                key={id}
                onClick={() => setPage(id)}
                className="flex items-center gap-1 px-2.5 py-1 rounded-lg text-xs shrink-0"
                style={{
                  backgroundColor: page === id ? 'var(--velo-elevated)' : 'transparent',
                  color: page === id ? 'var(--velo-accent)' : 'var(--velo-muted)',
                }}
              >
                <Icon className="h-3.5 w-3.5" /> {label}
              </button>
            ))}
          </nav>
        </header>

        {/* Remote Sibling Context Bar when controlling a linked instance in-tab */}
        {activeSibling && page !== 'fleet' && (
          <div
            className="border-b px-4 md:px-6 py-2 flex flex-wrap items-center justify-between gap-2 text-xs"
            style={{
              backgroundColor: 'color-mix(in srgb, var(--velo-accent-2) 12%, var(--velo-surface))',
              borderColor: 'color-mix(in srgb, var(--velo-accent-2) 32%, var(--velo-border))',
            }}
          >
            <div className="flex items-center gap-2 min-w-0">
              <span className="h-2 w-2 rounded-full bg-sky-400 shrink-0" />
              <span style={{ color: 'var(--velo-muted)' }}>Controlling remote instance:</span>
              <strong className="truncate">{activeInstanceName}</strong>
              {sysInfo?.version && (
                <span className="font-mono text-[11px] opacity-70">v{sysInfo.version}</span>
              )}
              <span
                className="velo-badge !text-[10px] !py-0 hidden sm:inline"
                style={{
                  backgroundColor: 'color-mix(in srgb, var(--velo-accent-2) 18%, transparent)',
                  color: 'var(--velo-text)',
                }}
              >
                In-Tab Fleet Proxy
              </span>
            </div>
            <div className="flex items-center gap-1.5">
              <button
                type="button"
                onClick={() => setPage('fleet')}
                className="velo-btn !py-1 !px-2 !text-[11px]"
              >
                <Network className="h-3 w-3" /> Shared Fleet
              </button>
              <button
                type="button"
                onClick={() => selectInstance(null)}
                className="velo-btn !py-1 !px-2 !text-[11px]"
              >
                <ArrowLeft className="h-3 w-3" /> Back to {effectiveTitle}
              </button>
              {(activeSibling.web_url || activeSibling.url) && (
                <a
                  href={activeSibling.web_url || activeSibling.url}
                  target="_blank"
                  rel="noreferrer"
                  className="velo-btn !p-1"
                  title={`Pop out ${activeInstanceName} in a new tab`}
                >
                  <ExternalLink className="h-3 w-3" />
                </a>
              )}
            </div>
          </div>
        )}

        <main
          className="flex-1 p-4 md:p-6 max-w-[1600px] w-full mx-auto"
          style={{ paddingBottom: logsOpen ? '42vh' : '2.5rem' }}
        >
          {page === 'fleet' && (
            <Fleet
              speedUnit={prefs.speedUnit}
              refreshGlow={prefs.refreshGlow}
              onSelectInstance={(id, targetPage) => selectInstance(id, targetPage)}
              onAddNzbForInstance={(id) => {
                selectInstance(id, 'fleet');
                setDroppedFiles([]);
                setAddOpen(true);
              }}
              onManageInstances={() => {
                setSettingsTab('instances');
                selectInstance(null, 'settings');
              }}
              onFleetMutated={refreshFleet}
              onToast={toast}
            />
          )}
          {page === 'dashboard' && (
            <Dashboard
              key={activeInstanceId ?? 'self'}
              telemetry={telemetry}
              telemetryHistory={telemetryHistory}
              queue={queue}
              recentHistory={recentHistory}
              servers={servers}
              sysInfo={sysInfo}
              prefs={prefs}
              onUpdatePrefs={updatePrefs}
              onNavigate={setPage}
              onOpenAdd={() => setAddOpen(true)}
              onPauseJob={(id) => api.pauseJob(id).then(refreshQueue)}
              onResumeJob={(id) => api.resumeJob(id).then(refreshQueue)}
              onDeleteJob={(id) =>
                api.deleteJob(id, true).then(() => {
                  toast('info', 'Job removed');
                  refreshQueue();
                })
              }
              onRetryHistory={(id) =>
                api
                  .retryHistory(id)
                  .then(() => {
                    toast('success', 'Job re-queued');
                    refreshQueue();
                  })
                  .catch((e) => toast('error', String(e)))
              }
            />
          )}
          {page === 'queue' && (
            <Queue
              key={activeInstanceId ?? 'self'}
              queue={queue}
              paused={paused}
              postprocPaused={telemetry?.postproc_paused ?? false}
              seasonOrder={seasonOrder}
              speedLimitKbps={telemetry?.speed_limit_kbps ?? 0}
              categories={categories}
              scripts={scripts}
              speedUnit={prefs.speedUnit}
              onOpenAdd={() => setAddOpen(true)}
              onToggleSeasonOrder={toggleSeasonOrder}
              onRefresh={refreshQueue}
              onToast={toast}
            />
          )}
          {page === 'history' && (
            <History
              key={activeInstanceId ?? 'self'}
              categories={categories}
              servers={servers}
              speedUnit={prefs.speedUnit}
              refreshSignal={historySignal}
              onToast={toast}
            />
          )}
          {page === 'servers' && (
            <Servers
              key={activeInstanceId ?? 'self'}
              liveStats={servers}
              speedUnit={prefs.speedUnit}
              onToast={toast}
            />
          )}
          {page === 'rules' && (
            <Rules
              key={activeInstanceId ?? 'self'}
              categories={categories}
              scripts={scripts}
              onToast={toast}
            />
          )}
          {page === 'automation' && (
            <Automation
              key={activeInstanceId ?? 'self'}
              categories={categories}
              onToast={toast}
            />
          )}
          {page === 'customize' && (
            <Customize prefs={prefs} onChange={updatePrefs} onToast={toast} />
          )}
          {page === 'settings' && (
            <Settings
              key={activeInstanceId ?? 'self'}
              initialTab={settingsTab}
              onConfigSaved={refreshMeta}
              onToast={toast}
            />
          )}
        </main>
      </div>

      {/* Global Drag & Drop NZB overlay */}
      {globalDrag && (
        <div
          className="fixed inset-0 z-[70] flex items-center justify-center pointer-events-none"
          style={{ backgroundColor: 'rgba(6, 12, 24, 0.82)', backdropFilter: 'blur(6px)' }}
        >
          <div
            className="rounded-2xl border-2 border-dashed px-14 py-10 text-center space-y-2"
            style={{ borderColor: 'var(--velo-accent)' }}
          >
            <FileUp className="h-12 w-12 mx-auto" style={{ color: 'var(--velo-accent)' }} />
            <div className="text-xl font-bold">Drop NZB file(s) to queue</div>
            <div className="text-xs" style={{ color: 'var(--velo-muted)' }}>
              Supports .nzb and .nzb.gz
            </div>
          </div>
        </div>
      )}

      <AddNzbModal
        open={addOpen}
        initialFiles={droppedFiles}
        targetInstanceName={siblings.length > 0 ? activeInstanceName : null}
        categories={categories}
        scripts={scripts}
        onClose={() => {
          setAddOpen(false);
          setDroppedFiles([]);
        }}
        onSuccess={(m) => {
          toast('success', activeSibling ? `[${activeInstanceName}] ${m}` : m);
          refreshQueue();
        }}
        onError={(m) => toast('error', m)}
      />

      <CommandPalette
        open={paletteOpen}
        paused={paused}
        seasonOrder={seasonOrder}
        hasFleet={siblings.length > 0}
        onClose={() => setPaletteOpen(false)}
        onNavigate={setPage}
        onOpenAdd={() => setAddOpen(true)}
        onTogglePause={() => (paused ? api.resumeAll() : api.pauseAll())}
        onToggleSeasonOrder={toggleSeasonOrder}
        onSortByEpisode={sortByEpisode}
        onToggleLogs={() => setLogsOpen((v) => !v)}
        onCheckUpdates={() => {
          setSettingsTab('updates');
          setPage('settings');
        }}
        onRenameTab={() => setRenameOpen(true)}
        onSetSpeed={(kbps) =>
          api
            .setSpeedLimit({ kbps })
            .then(() =>
              toast(
                'info',
                kbps === 0 ? 'Speed limit: Unlimited' : `Speed capped at ${kbps / 1024} MiB/s`,
              ),
            )
        }
        onApplyPreset={applyPreset}
      />

      <RenameTabModal
        open={renameOpen}
        tabTitle={prefs.tabTitle}
        showSpeedInTitle={prefs.showSpeedInTitle}
        speedUnit={prefs.speedUnit}
        speedBps={speedBps}
        paused={paused}
        queueLength={queue.length}
        onClose={closeRename}
        onSave={(nextTitle, nextShowSpeed) => {
          updatePrefs({ ...prefs, tabTitle: nextTitle, showSpeedInTitle: nextShowSpeed }, true);
          toast(
            'success',
            nextTitle
              ? `Renamed browser tab to "${nextTitle}"`
              : `Reset browser tab title to ${DEFAULT_TAB_TITLE}`,
          );
        }}
      />

      <LogDrawer
        open={logsOpen}
        logs={logs}
        onClose={() => setLogsOpen(false)}
        onCopy={() => toast('info', 'Copied logs to clipboard')}
      />

      <PasswordPromptHost
        items={passwordPrompts}
        onDismiss={(id) => setPasswordPrompts((prev) => prev.filter((p) => p.job_id !== id))}
        onSubmitted={(name) => {
          toast('success', `Saved archive password for "${name}"`);
          refreshQueue();
        }}
        onError={(m) => toast('error', m)}
      />

      <ToastHost
        toasts={toasts}
        onDismiss={(id) => setToasts((prev) => prev.filter((t) => t.id !== id))}
      />
    </div>
  );
};
