import type {
  AppConfig,
  AuthStatus,
  CategoryConfig,
  ExternalToolStatus,
  FleetOverview,
  HistoryRecord,
  InstanceActionResult,
  InstanceLiveStatus,
  JobFileRecord,
  JobView,
  LogEntry,
  NzbInspectResult,
  RssFeedConfig,
  RssFeedStatus,
  RssItem,
  RuleConfig,
  RuleOutcome,
  SabImportReport,
  ScheduleRuleConfig,
  ServerAnalyticsResponse,
  ServerConfig,
  ServerRuntimeStats,
  ServerTestResult,
  SiblingInstanceConfig,
  SorterConfig,
  SorterPreviewResult,
  SystemInfo,
  TelemetrySnapshot,
  UiPreferences,
  UpdateStatus,
  WatchedFolderConfig,
  WebhookConfig,
  YencBenchmarkResult,
} from './types';

const API_KEY_STORAGE = 'velonzb_api_key';

let activeInstanceId: string | null = null;

export function getActiveInstanceId(): string | null {
  return activeInstanceId;
}

export function setActiveInstanceId(id: string | null) {
  activeInstanceId = id && id !== 'self' ? id : null;
}

export function getStoredApiKey(): string {
  return localStorage.getItem(API_KEY_STORAGE) || '';
}

export function setStoredApiKey(key: string) {
  if (key.trim()) {
    localStorage.setItem(API_KEY_STORAGE, key.trim());
  } else {
    localStorage.removeItem(API_KEY_STORAGE);
  }
}

function isHostOnlyPath(path: string): boolean {
  return (
    path.startsWith('/auth/') ||
    path === '/instances' ||
    path.startsWith('/instances/') ||
    path === '/ui' ||
    path.startsWith('/ui?')
  );
}

async function req<T>(
  path: string,
  init: RequestInit = {},
  target: 'active' | 'local' | string = 'active',
): Promise<T> {
  const headers = new Headers(init.headers);
  const apiKey = getStoredApiKey();
  if (apiKey) {
    headers.set('X-Api-Key', apiKey);
  }
  if (init.body && !(init.body instanceof FormData) && !headers.has('Content-Type')) {
    headers.set('Content-Type', 'application/json');
  }

  let effectivePath = path;
  if (target !== 'local' && !isHostOnlyPath(path)) {
    const instId = target === 'active' ? activeInstanceId : target === 'self' ? null : target;
    if (instId) {
      effectivePath = `/instances/${encodeURIComponent(instId)}/proxy${path}`;
    }
  }

  const resp = await fetch(`/api/v1${effectivePath}`, {
    credentials: 'same-origin',
    ...init,
    headers,
  });
  if (resp.status === 401) {
    throw new Error('UNAUTHORIZED');
  }
  const text = await resp.text();
  if (!resp.ok) {
    try {
      const parsed = JSON.parse(text);
      throw new Error(parsed.error || `HTTP ${resp.status}`);
    } catch (e) {
      if (e instanceof Error && e.message !== 'UNAUTHORIZED') {
        throw e;
      }
      throw new Error(text || `HTTP ${resp.status}`);
    }
  }
  if (!text) return undefined as T;
  const ct = resp.headers.get('content-type') || '';
  if (ct.includes('application/json')) {
    return JSON.parse(text) as T;
  }
  return text as T;
}

export const api = {
  authStatus: () => req<AuthStatus>('/auth/status'),
  authLogin: (payload: { username?: string; password?: string; api_key?: string }) =>
    req<{ ok: boolean; user: string }>('/auth/login', {
      method: 'POST',
      body: JSON.stringify(payload),
    }),
  authLogout: () => req<{ ok: boolean }>('/auth/logout', { method: 'POST' }),
  authSetPassword: (payload: {
    username?: string;
    password?: string;
    clear?: boolean;
    enable_auth?: boolean;
  }) =>
    req<{ ok: boolean; password_login_enabled: boolean; require_auth?: boolean }>(
      '/auth/password',
      { method: 'POST', body: JSON.stringify(payload) },
    ),

  systemInfo: () => req<SystemInfo>('/system/info'),
  localSystemInfo: () => req<SystemInfo>('/system/info', {}, 'local'),
  systemTools: () => req<ExternalToolStatus[]>('/system/tools'),
  systemScripts: () => req<string[]>('/system/scripts'),
  systemLogs: (limit = 200) => req<LogEntry[]>(`/system/logs?limit=${limit}`),
  systemTelemetry: () => req<TelemetrySnapshot[]>('/system/telemetry'),
  systemTelemetryLatest: () => req<TelemetrySnapshot[]>('/system/telemetry?latest=true'),
  runBenchmark: (size_mb = 32, compare_scalar = true) =>
    req<{ simd: YencBenchmarkResult; scalar: YencBenchmarkResult | null; speedup: number | null }>(
      '/system/benchmark',
      { method: 'POST', body: JSON.stringify({ size_mb, compare_scalar }) },
    ),
  getUpdates: () => req<UpdateStatus>('/system/updates'),
  checkUpdates: () => req<UpdateStatus>('/system/updates/check', { method: 'POST' }),
  applyUpdate: (waitForIdle = true) =>
    req<UpdateStatus>('/system/updates/apply', {
      method: 'POST',
      body: JSON.stringify({ wait_for_idle: waitForIdle }),
    }),
  cancelUpdate: () => req<UpdateStatus>('/system/updates/cancel', { method: 'POST' }),
  rollbackUpdate: () => req<UpdateStatus>('/system/updates/rollback', { method: 'POST' }),

  getQueue: () =>
    req<{
      jobs: JobView[];
      paused: boolean;
      postproc_paused: boolean;
      prioritize_episodes_by_season_order?: boolean;
    }>('/queue'),
  uploadNzbs: (form: FormData) =>
    req<{ added: JobView[]; errors: { file: string; error: string }[] }>('/queue/upload', {
      method: 'POST',
      body: form,
    }),
  inspectNzbs: (form: FormData) =>
    req<{ items: NzbInspectResult[]; errors: { file: string; error: string }[] }>('/queue/inspect', {
      method: 'POST',
      body: form,
    }),
  inspectNzbUrl: (payload: Record<string, unknown>) =>
    req<NzbInspectResult>('/queue/inspect-url', {
      method: 'POST',
      body: JSON.stringify(payload),
    }),
  addNzbUrl: (payload: Record<string, unknown>) =>
    req<JobView>('/queue/url', { method: 'POST', body: JSON.stringify(payload) }),
  pauseAll: () => req('/queue/pause', { method: 'POST' }),
  pauseFor: (minutes: number) =>
    req<{ paused: boolean; pause_remaining_secs: number }>('/queue/pause-for', {
      method: 'POST',
      body: JSON.stringify({ minutes }),
    }),
  resumeAll: () => req('/queue/resume', { method: 'POST' }),
  pausePostProc: () => req('/queue/postproc/pause', { method: 'POST' }),
  resumePostProc: () => req('/queue/postproc/resume', { method: 'POST' }),
  reorderQueue: (ids: string[]) =>
    req('/queue/reorder', { method: 'POST', body: JSON.stringify({ ids }) }),
  sortQueue: (sort: 'name' | 'size' | 'avg_age' | 'priority' | 'episode', desc = false) =>
    req('/queue/sort', { method: 'POST', body: JSON.stringify({ sort, desc }) }),
  setSeasonOrder: (enabled: boolean) =>
    req<{ ok: boolean; enabled: boolean }>('/queue/season-order', {
      method: 'POST',
      body: JSON.stringify({ enabled }),
    }),
  setSpeedLimit: (payload: { kbps?: number; percent?: number }) =>
    req('/queue/speedlimit', { method: 'POST', body: JSON.stringify(payload) }),
  patchJob: (id: string, payload: Record<string, unknown>) =>
    req<JobView>(`/queue/${id}`, { method: 'PATCH', body: JSON.stringify(payload) }),
  deleteJob: (id: string, deleteFiles = true) =>
    req(`/queue/${id}?delete_files=${deleteFiles}`, { method: 'DELETE' }),
  pauseJob: (id: string) => req<JobView>(`/queue/${id}/pause`, { method: 'POST' }),
  resumeJob: (id: string) => req<JobView>(`/queue/${id}/resume`, { method: 'POST' }),
  getJobFiles: (id: string) => req<JobFileRecord[]>(`/queue/${id}/files`),
  setFilePaused: (id: string, fileId: number, paused: boolean) =>
    req(`/queue/${id}/files/${fileId}`, { method: 'PATCH', body: JSON.stringify({ paused }) }),
  deleteJobFile: (id: string, fileId: number) =>
    req(`/queue/${id}/files/${fileId}`, { method: 'DELETE' }),

  getHistory: (params: {
    start?: number;
    limit?: number;
    category?: string;
    search?: string;
    failed_only?: boolean;
    include_archived?: boolean;
  }) => {
    const q = new URLSearchParams();
    if (params.start) q.set('start', String(params.start));
    if (params.limit) q.set('limit', String(params.limit));
    if (params.category) q.set('category', params.category);
    if (params.search) q.set('search', params.search);
    if (params.failed_only) q.set('failed_only', 'true');
    if (params.include_archived === false) q.set('include_archived', 'false');
    return req<{ items: HistoryRecord[]; total: number }>(`/history?${q.toString()}`);
  },
  deleteHistory: (id: string, deleteFiles = false) =>
    req(`/history/${id}?delete_files=${deleteFiles}`, { method: 'DELETE' }),
  retryHistory: (id: string, password?: string) =>
    req(`/history/${id}/retry`, {
      method: 'POST',
      body: JSON.stringify({ password: password || null }),
    }),
  purgeHistory: (failedOnly = false) =>
    req<{ removed: number }>('/history/purge', {
      method: 'POST',
      body: JSON.stringify({ failed_only: failedOnly }),
    }),
  retryAllHistory: () => req<{ retried: number }>('/history/retry-all', { method: 'POST' }),
  markHistoryCompleted: (id: string) =>
    req(`/history/${id}/mark-completed`, { method: 'POST' }),

  getServers: () =>
    req<{ configs: ServerConfig[]; stats: ServerRuntimeStats[] }>('/servers'),
  getServerAnalytics: (days = 30) =>
    req<ServerAnalyticsResponse>(`/servers/analytics?days=${days}`),
  createServer: (srv: ServerConfig) =>
    req<ServerConfig>('/servers', { method: 'POST', body: JSON.stringify(srv) }),
  updateServer: (id: string, srv: ServerConfig) =>
    req<ServerConfig>(`/servers/${id}`, { method: 'PUT', body: JSON.stringify(srv) }),
  deleteServer: (id: string) => req(`/servers/${id}`, { method: 'DELETE' }),
  testServer: (srv: ServerConfig) =>
    req<ServerTestResult>('/servers/test', { method: 'POST', body: JSON.stringify(srv) }),
  resetServerCircuit: (id: string) =>
    req(`/servers/${id}/reset-circuit`, { method: 'POST' }),

  getCategories: () => req<CategoryConfig[]>('/categories'),
  saveCategories: (cats: CategoryConfig[]) =>
    req<CategoryConfig[]>('/categories', { method: 'PUT', body: JSON.stringify(cats) }),

  getRules: () => req<RuleConfig[]>('/rules'),
  saveRules: (rules: RuleConfig[]) =>
    req<RuleConfig[]>('/rules', { method: 'PUT', body: JSON.stringify(rules) }),
  testRules: (ctx: Record<string, unknown>) =>
    req<RuleOutcome>('/rules/test', { method: 'POST', body: JSON.stringify(ctx) }),

  getSorters: () => req<SorterConfig[]>('/sorters'),
  saveSorters: (sorters: SorterConfig[]) =>
    req<SorterConfig[]>('/sorters', { method: 'PUT', body: JSON.stringify(sorters) }),
  previewSorter: (payload: {
    release_name: string;
    category?: string;
    ext?: string;
    sorter?: Partial<SorterConfig>;
  }) =>
    req<SorterPreviewResult>('/sorters/preview', {
      method: 'POST',
      body: JSON.stringify(payload),
    }),

  getRss: () => req<{ feeds: RssFeedConfig[]; statuses: RssFeedStatus[] }>('/rss'),
  saveRss: (feeds: RssFeedConfig[]) =>
    req<RssFeedConfig[]>('/rss', { method: 'PUT', body: JSON.stringify(feeds) }),
  pollRss: (id: string) =>
    req<{ ok: boolean; items_found: number; enqueued: number }>(`/rss/${id}/poll`, {
      method: 'POST',
    }),
  previewRss: (feed: RssFeedConfig) =>
    req<{ items: RssItem[] }>('/rss/preview', { method: 'POST', body: JSON.stringify(feed) }),

  getSchedules: () => req<ScheduleRuleConfig[]>('/schedules'),
  saveSchedules: (rules: ScheduleRuleConfig[]) =>
    req<ScheduleRuleConfig[]>('/schedules', { method: 'PUT', body: JSON.stringify(rules) }),

  getWebhooks: () => req<WebhookConfig[]>('/webhooks'),
  saveWebhooks: (hooks: WebhookConfig[]) =>
    req<WebhookConfig[]>('/webhooks', { method: 'PUT', body: JSON.stringify(hooks) }),
  testWebhook: (id: string) =>
    req<{ ok: boolean; error?: string }>(`/webhooks/${id}/test`, { method: 'POST' }),

  getWatched: () => req<WatchedFolderConfig[]>('/watched-folders'),
  saveWatched: (folders: WatchedFolderConfig[]) =>
    req<WatchedFolderConfig[]>('/watched-folders', { method: 'PUT', body: JSON.stringify(folders) }),

  getInstances: () => req<SiblingInstanceConfig[]>('/instances', {}, 'local'),
  saveInstances: (instances: SiblingInstanceConfig[]) =>
    req<SiblingInstanceConfig[]>(
      '/instances',
      { method: 'PUT', body: JSON.stringify(instances) },
      'local',
    ),
  getInstancesStatus: () => req<InstanceLiveStatus[]>('/instances/status', {}, 'local'),
  getFleetOverview: (historyLimit = 25) =>
    req<FleetOverview>(`/instances/overview?history_limit=${historyLimit}`, {}, 'local'),
  testInstance: (inst: SiblingInstanceConfig) =>
    req<InstanceLiveStatus>(
      '/instances/test',
      { method: 'POST', body: JSON.stringify(inst) },
      'local',
    ),
  fleetCheckUpdates: () =>
    req<InstanceActionResult[]>('/instances/check-updates', { method: 'POST' }, 'local'),
  fleetUpdateAll: (waitForIdle = true) =>
    req<InstanceActionResult[]>(
      '/instances/update-all',
      {
        method: 'POST',
        body: JSON.stringify({ wait_for_idle: waitForIdle }),
      },
      'local',
    ),
  fleetPauseAll: () =>
    req<InstanceActionResult[]>('/instances/pause-all', { method: 'POST' }, 'local'),
  fleetResumeAll: () =>
    req<InstanceActionResult[]>('/instances/resume-all', { method: 'POST' }, 'local'),

  // Direct per-instance actions used from the Shared Fleet Dashboard
  instancePauseAll: (instanceId: string) =>
    req('/queue/pause', { method: 'POST' }, instanceId === 'self' ? 'local' : instanceId),
  instanceResumeAll: (instanceId: string) =>
    req('/queue/resume', { method: 'POST' }, instanceId === 'self' ? 'local' : instanceId),
  instanceSetSpeedLimit: (instanceId: string, kbps: number) =>
    req(
      '/queue/speedlimit',
      { method: 'POST', body: JSON.stringify({ kbps }) },
      instanceId === 'self' ? 'local' : instanceId,
    ),
  instancePauseJob: (instanceId: string, jobId: string) =>
    req<JobView>(
      `/queue/${jobId}/pause`,
      { method: 'POST' },
      instanceId === 'self' ? 'local' : instanceId,
    ),
  instanceResumeJob: (instanceId: string, jobId: string) =>
    req<JobView>(
      `/queue/${jobId}/resume`,
      { method: 'POST' },
      instanceId === 'self' ? 'local' : instanceId,
    ),
  instanceDeleteJob: (instanceId: string, jobId: string, deleteFiles = true) =>
    req(
      `/queue/${jobId}?delete_files=${deleteFiles}`,
      { method: 'DELETE' },
      instanceId === 'self' ? 'local' : instanceId,
    ),
  instanceRetryHistory: (instanceId: string, histId: string) =>
    req(
      `/history/${histId}/retry`,
      { method: 'POST', body: JSON.stringify({ password: null }) },
      instanceId === 'self' ? 'local' : instanceId,
    ),
  instanceDeleteHistory: (instanceId: string, histId: string, deleteFiles = false) =>
    req(
      `/history/${histId}?delete_files=${deleteFiles}`,
      { method: 'DELETE' },
      instanceId === 'self' ? 'local' : instanceId,
    ),
  instanceApplyUpdate: (instanceId: string, waitForIdle = true) =>
    req<UpdateStatus>(
      '/system/updates/apply',
      { method: 'POST', body: JSON.stringify({ wait_for_idle: waitForIdle }) },
      instanceId === 'self' ? 'local' : instanceId,
    ),

  getConfig: () => req<AppConfig>('/config'),
  patchConfig: (
    patch: Partial<Pick<AppConfig, 'http' | 'paths' | 'engine' | 'tools' | 'updates'>>,
  ) => req<AppConfig>('/config', { method: 'PATCH', body: JSON.stringify(patch) }),
  rotateKeys: (which: 'api' | 'nzb' | 'both' = 'both') =>
    req<{ api_key: string; nzb_key: string }>('/config/rotate-keys', {
      method: 'POST',
      body: JSON.stringify({ which }),
    }),
  exportConfig: () => req<string>('/config/export'),
  importConfig: (toml: string) =>
    req<AppConfig>('/config/import', { method: 'POST', body: JSON.stringify({ toml }) }),
  importSabnzbdIni: (
    ini: string,
    options: {
      import_servers: boolean;
      import_categories: boolean;
      import_api_keys: boolean;
      import_paths: boolean;
      import_misc_tuning: boolean;
      replace_existing: boolean;
    },
  ) =>
    req<{ report: SabImportReport; config: AppConfig }>('/config/import-sabnzbd', {
      method: 'POST',
      body: JSON.stringify({ ini, options }),
    }),

  getUi: () => req<Partial<UiPreferences>>('/ui'),
  saveUi: (ui: UiPreferences) =>
    req<UiPreferences>('/ui', { method: 'PUT', body: JSON.stringify(ui) }),
};
