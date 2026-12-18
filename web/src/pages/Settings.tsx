import React, { useEffect, useState } from 'react';
import {
  CheckCircle2,
  CircleArrowUp,
  Copy,
  Cpu,
  Download,
  ExternalLink,
  Folder,
  Gauge,
  KeyRound,
  Network,
  Plus,
  RefreshCw,
  RotateCcw,
  Save,
  ShieldCheck,
  Tags,
  Trash2,
  Wrench,
  XCircle,
} from 'lucide-react';
import { api } from '../api/client';
import type {
  AppConfig,
  CategoryConfig,
  ExternalToolStatus,
  InstanceLiveStatus,
  SabImportReport,
  SiblingInstanceConfig,
  UpdateStatus,
  YencBenchmarkResult,
} from '../api/types';
import { formatBytes, formatRelativeTime } from '../utils/format';

export type SettingsTab =
  | 'engine'
  | 'paths'
  | 'categories'
  | 'tools'
  | 'api'
  | 'instances'
  | 'updates'
  | 'bench';

interface Props {
  initialTab?: SettingsTab;
  onConfigSaved: () => void;
  onToast: (kind: 'success' | 'error' | 'info', msg: string) => void;
}

export const Settings: React.FC<Props> = ({ initialTab, onConfigSaved, onToast }) => {
  const [tab, setTab] = useState<SettingsTab>(initialTab ?? 'engine');
  const [cfg, setCfg] = useState<AppConfig | null>(null);
  const [tools, setTools] = useState<ExternalToolStatus[]>([]);
  const [scripts, setScripts] = useState<string[]>([]);
  const [updateStatus, setUpdateStatus] = useState<UpdateStatus | null>(null);
  const [checkingUpdates, setCheckingUpdates] = useState(false);
  const [waitForIdle, setWaitForIdle] = useState(true);
  const [instanceTestResults, setInstanceTestResults] = useState<
    Record<string, InstanceLiveStatus>
  >({});
  const [testingInstanceId, setTestingInstanceId] = useState<string | null>(null);
  const [benchBusy, setBenchBusy] = useState(false);
  const [benchMb, setBenchMb] = useState(64);
  const [benchRes, setBenchRes] = useState<{
    simd: YencBenchmarkResult;
    scalar: YencBenchmarkResult | null;
    speedup: number | null;
  } | null>(null);
  const [rawToml, setRawToml] = useState('');
  const [sabIni, setSabIni] = useState('');
  const [sabOpts, setSabOpts] = useState({
    import_servers: true,
    import_categories: true,
    import_api_keys: true,
    import_paths: false,
    import_misc_tuning: true,
    replace_existing: false,
  });
  const [sabReport, setSabReport] = useState<SabImportReport | null>(null);
  const [newAuthUser, setNewAuthUser] = useState('admin');
  const [newAuthPass, setNewAuthPass] = useState('');

  const load = async () => {
    try {
      const [c, t, sc, upd] = await Promise.all([
        api.getConfig(),
        api.systemTools(),
        api.systemScripts(),
        api.getUpdates().catch(() => null),
      ]);
      setCfg(c);
      setNewAuthUser(c.http.auth_username || 'admin');
      setTools(t);
      setScripts(sc);
      if (upd) setUpdateStatus(upd);
    } catch (e) {
      onToast('error', e instanceof Error ? e.message : 'Failed loading config');
    }
  };

  useEffect(() => {
    load();
  }, []);

  useEffect(() => {
    if (initialTab) setTab(initialTab);
  }, [initialTab]);

  // Poll live update progress while an update/rollback is active
  const activeUpdatePhase = updateStatus?.phase;
  useEffect(() => {
    if (
      !activeUpdatePhase ||
      activeUpdatePhase === 'idle' ||
      activeUpdatePhase === 'error'
    ) {
      return;
    }
    const id = window.setInterval(() => {
      api
        .getUpdates()
        .then(setUpdateStatus)
        .catch(() => {});
    }, 1000);
    return () => window.clearInterval(id);
  }, [activeUpdatePhase]);

  if (!cfg) {
    return (
      <div className="velo-card p-12 text-center text-sm" style={{ color: 'var(--velo-muted)' }}>
        Loading configuration...
      </div>
    );
  }

  const savePatch = async () => {
    try {
      const updated = await api.patchConfig({
        http: cfg.http,
        paths: cfg.paths,
        engine: cfg.engine,
        tools: cfg.tools,
        updates: cfg.updates,
      });
      setCfg(updated);
      onConfigSaved();
      onToast('success', 'Settings saved & applied live');
    } catch (e) {
      onToast('error', e instanceof Error ? e.message : 'Save failed');
    }
  };

  const saveCats = async () => {
    try {
      const saved = await api.saveCategories(cfg.categories);
      setCfg({ ...cfg, categories: saved });
      onConfigSaved();
      onToast('success', 'Categories saved');
    } catch (e) {
      onToast('error', e instanceof Error ? e.message : 'Failed saving categories');
    }
  };

  const copy = (txt: string, label: string) => {
    navigator.clipboard?.writeText(txt);
    onToast('info', `Copied ${label}`);
  };

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h1 className="text-xl font-bold tracking-tight">Settings & Performance Tuning</h1>
          <p className="text-xs" style={{ color: 'var(--velo-muted)' }}>
            Live-reloaded TOML configuration, SIMD yEnc tuning, categories, external tools, and *arr SABnzbd API
          </p>
        </div>
        {tab !== 'categories' && tab !== 'instances' && tab !== 'bench' && (
          <button onClick={savePatch} className="velo-btn velo-btn-primary">
            <Save className="h-4 w-4" /> Save Settings
          </button>
        )}
      </div>

      <div className="flex flex-wrap gap-2">
        {([
          ['engine', 'Engine & I/O', Cpu],
          ['paths', 'Directories', Folder],
          ['categories', 'Categories', Tags],
          ['tools', 'External Tools', Wrench],
          ['api', 'API & *arr Apps', KeyRound],
          ['instances', 'Instances', Network],
          ['updates', 'Updates', CircleArrowUp],
          ['bench', 'Benchmark & Backup', Gauge],
        ] as const).map(([id, label, Icon]) => (
          <button
            key={id}
            onClick={() => setTab(id)}
            className={`velo-btn !text-xs ${tab === id ? 'velo-btn-primary' : ''}`}
          >
            <Icon className="h-3.5 w-3.5" /> {label}
            {id === 'updates' && updateStatus?.update_available && (
              <span className="ml-1 h-2 w-2 rounded-full bg-emerald-400" />
            )}
          </button>
        ))}
      </div>

      {tab === 'engine' && (
        <div className="velo-card p-5 space-y-5 text-xs">
          <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 gap-4">
            <label className="flex flex-col gap-1">
              <span style={{ color: 'var(--velo-muted)' }}>Max Speed Limit KB/s (0 = unlimited)</span>
              <input
                type="number"
                min={0}
                className="velo-input"
                value={cfg.engine.max_speed_kbps}
                onChange={(e) =>
                  setCfg({ ...cfg, engine: { ...cfg.engine, max_speed_kbps: Number(e.target.value) } })
                }
              />
            </label>
            <div className="flex flex-col gap-1.5">
              <div className="flex items-center justify-between gap-2">
                <span style={{ color: 'var(--velo-muted)' }}>RAM Article Write Cache (MiB)</span>
                <span
                  className="text-[11px] font-medium tabular-nums"
                  style={{ color: 'var(--velo-accent)' }}
                >
                  {cfg.engine.article_cache_mb === 0
                    ? 'Off'
                    : cfg.engine.article_cache_mb >= 1024
                      ? `${(cfg.engine.article_cache_mb / 1024).toFixed(cfg.engine.article_cache_mb % 1024 === 0 ? 0 : 1)} GiB`
                      : `${cfg.engine.article_cache_mb} MiB`}
                </span>
              </div>
              <input
                type="number"
                min={0}
                max={65536}
                step={64}
                className="velo-input"
                value={cfg.engine.article_cache_mb}
                onChange={(e) => {
                  const val = Math.max(
                    0,
                    Math.min(65536, Math.floor(Number(e.target.value) || 0)),
                  );
                  setCfg({ ...cfg, engine: { ...cfg.engine, article_cache_mb: val } });
                }}
              />
              <div className="flex flex-wrap gap-1">
                {(
                  [
                    [0, 'Off'],
                    [256, '256M'],
                    [1024, '1G'],
                    [2048, '2G'],
                    [4096, '4G'],
                    [8192, '8G'],
                    [16384, '16G'],
                  ] as const
                ).map(([mb, label]) => (
                  <button
                    key={mb}
                    type="button"
                    onClick={() =>
                      setCfg({ ...cfg, engine: { ...cfg.engine, article_cache_mb: mb } })
                    }
                    className={`px-1.5 py-0.5 rounded text-[10px] font-medium transition-colors ${
                      cfg.engine.article_cache_mb === mb
                        ? 'velo-btn-primary'
                        : 'velo-elevated opacity-80 hover:opacity-100'
                    }`}
                  >
                    {label}
                  </button>
                ))}
              </div>
            </div>
            <label className="flex flex-col gap-1">
              <span style={{ color: 'var(--velo-muted)' }}>Default NNTP Pipeline Depth (1–16)</span>
              <input
                type="number"
                min={1}
                max={16}
                className="velo-input"
                value={cfg.engine.default_pipeline_depth}
                onChange={(e) =>
                  setCfg({
                    ...cfg,
                    engine: { ...cfg.engine, default_pipeline_depth: Number(e.target.value) },
                  })
                }
              />
            </label>
            <label className="flex flex-col gap-1">
              <span style={{ color: 'var(--velo-muted)' }}>Multi-Server Routing Strategy</span>
              <select
                className="velo-input"
                value={cfg.engine.routing_strategy}
                onChange={(e) =>
                  setCfg({
                    ...cfg,
                    engine: {
                      ...cfg.engine,
                      routing_strategy: e.target.value as AppConfig['engine']['routing_strategy'],
                    },
                  })
                }
              >
                <option value="smart_score">Smart Score (Priority + Latency + Headroom)</option>
                <option value="strict_priority">Strict Priority Order</option>
                <option value="round_robin">Balanced Round-Robin</option>
              </select>
            </label>
            <label className="flex flex-col gap-1">
              <span style={{ color: 'var(--velo-muted)' }}>Direct-Unpack Workers</span>
              <input
                type="number"
                min={1}
                max={8}
                className="velo-input"
                value={cfg.engine.direct_unpack_threads}
                onChange={(e) =>
                  setCfg({
                    ...cfg,
                    engine: { ...cfg.engine, direct_unpack_threads: Number(e.target.value) },
                  })
                }
              />
            </label>
            <label className="flex flex-col gap-1">
              <span style={{ color: 'var(--velo-muted)' }}>Post-Processing Workers</span>
              <input
                type="number"
                min={1}
                max={8}
                className="velo-input"
                value={cfg.engine.postproc_threads}
                onChange={(e) =>
                  setCfg({
                    ...cfg,
                    engine: { ...cfg.engine, postproc_threads: Number(e.target.value) },
                  })
                }
              />
            </label>
            <label className="flex flex-col gap-1">
              <span style={{ color: 'var(--velo-muted)' }}>Pause on Low Disk Free (MiB)</span>
              <input
                type="number"
                min={0}
                className="velo-input"
                value={cfg.engine.pause_on_low_disk_mb}
                onChange={(e) =>
                  setCfg({
                    ...cfg,
                    engine: { ...cfg.engine, pause_on_low_disk_mb: Number(e.target.value) },
                  })
                }
              />
            </label>
            <label className="flex flex-col gap-1">
              <span style={{ color: 'var(--velo-muted)' }}>Sample Max Size (MiB)</span>
              <input
                type="number"
                min={0}
                className="velo-input"
                value={cfg.engine.sample_max_mb}
                onChange={(e) =>
                  setCfg({ ...cfg, engine: { ...cfg.engine, sample_max_mb: Number(e.target.value) } })
                }
              />
            </label>
            <label className="flex flex-col gap-1">
              <span style={{ color: 'var(--velo-muted)' }}>History Retention (days, 0=forever)</span>
              <input
                type="number"
                min={0}
                className="velo-input"
                value={cfg.engine.history_retention_days}
                onChange={(e) =>
                  setCfg({
                    ...cfg,
                    engine: { ...cfg.engine, history_retention_days: Number(e.target.value) },
                  })
                }
              />
            </label>
            <label className="flex flex-col gap-1">
              <span style={{ color: 'var(--velo-muted)' }}>Nested Unpack Max Depth (1–8)</span>
              <input
                type="number"
                min={1}
                max={8}
                className="velo-input"
                value={cfg.engine.recursive_unpack_max_depth}
                onChange={(e) =>
                  setCfg({
                    ...cfg,
                    engine: {
                      ...cfg.engine,
                      recursive_unpack_max_depth: Number(e.target.value),
                    },
                  })
                }
              />
            </label>
            <label className="flex flex-col gap-1">
              <span style={{ color: 'var(--velo-muted)' }}>STAT Pre-Check Sample Count</span>
              <input
                type="number"
                min={3}
                max={50}
                className="velo-input"
                value={cfg.engine.check_sample_segments}
                onChange={(e) =>
                  setCfg({
                    ...cfg,
                    engine: { ...cfg.engine, check_sample_segments: Number(e.target.value) },
                  })
                }
              />
            </label>
            <label className="flex flex-col gap-1">
              <span style={{ color: 'var(--velo-muted)' }}>Unwanted Extension Action</span>
              <select
                className="velo-input"
                value={cfg.engine.unwanted_extension_action}
                onChange={(e) =>
                  setCfg({
                    ...cfg,
                    engine: {
                      ...cfg.engine,
                      unwanted_extension_action: e.target.value as AppConfig['engine']['unwanted_extension_action'],
                    },
                  })
                }
              >
                <option value="ignore">Ignore (Allow)</option>
                <option value="delete_files">Delete Matching Files</option>
                <option value="pause">Pause Job for Review</option>
                <option value="fail">Fail Job</option>
              </select>
            </label>
          </div>

          <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 gap-3 pt-2 border-t" style={{ borderColor: 'var(--velo-border)' }}>
            {([
              ['simd_yenc', 'SIMD AVX2/SSE2/NEON yEnc (+ UU/Base64 fallback)'],
              ['auto_pipeline_fallback', 'Auto-fallback to 1x BODY if server rejects pipeline'],
              ['fill_idle_connections', 'Spill idle sockets into next queued job'],
              ['check_before_download', 'Pre-download STAT availability probe'],
              ['preallocate_files', 'Pre-allocate output files (anti-fragmentation)'],
              ['smart_par2_hold', 'Smart PAR2 Hold (defer recovery blocks)'],
              ['sfv_verify', 'Verify .sfv CRC32 files in parallel'],
              ['direct_unpack', 'Direct-Unpack archives while downloading'],
              ['streaming_direct_unpack', 'Streaming mid-set RAR Direct-Unpack (unrar -vp)'],
              ['join_split_files', 'Join binary split files (.001 / .002 / .003)'],
              ['flatten_single_subdir', 'Flatten redundant single subfolder (keeps BDMV)'],
              ['fail_on_encrypted_no_password', 'Abort early on encrypted archive w/o password'],
              ['abort_on_unrepairable', 'Abort early if missing > PAR2 recovery'],
              ['deobfuscate_filenames', 'Deobfuscate via PAR2 MD5 + media heuristics'],
              ['remove_sample_files', 'Remove sample videos after unpack'],
              ['duplicate_detection', 'Reject duplicate NZBs'],
              ['preserve_history_on_arr_delete', 'Keep full history when *arr apps remove items'],
              [
                'prioritize_episodes_by_season_order',
                'Prioritize episodes by season order (S01E01 → S01E02 per show, preempt later eps)',
              ],
              ['create_job_folder', 'Create subfolder per completed job'],
            ] as const).map(([key, label]) => (
              <label key={key} className="flex items-center gap-2 cursor-pointer">
                <input
                  type="checkbox"
                  checked={cfg.engine[key]}
                  onChange={(e) =>
                    setCfg({ ...cfg, engine: { ...cfg.engine, [key]: e.target.checked } })
                  }
                />
                <span>{label}</span>
              </label>
            ))}
          </div>

          <div className="grid grid-cols-1 md:grid-cols-2 gap-4 pt-2 border-t" style={{ borderColor: 'var(--velo-border)' }}>
            <label className="flex flex-col gap-1">
              <span style={{ color: 'var(--velo-muted)' }}>Cleanup Extensions (comma-separated)</span>
              <input
                className="velo-input font-mono"
                value={cfg.engine.cleanup_extensions.join(', ')}
                onChange={(e) =>
                  setCfg({
                    ...cfg,
                    engine: {
                      ...cfg.engine,
                      cleanup_extensions: e.target.value
                        .split(',')
                        .map((s) => s.trim())
                        .filter(Boolean),
                    },
                  })
                }
              />
            </label>
            <label className="flex flex-col gap-1">
              <span style={{ color: 'var(--velo-muted)' }}>Unwanted Safety Extensions (comma-separated)</span>
              <input
                className="velo-input font-mono"
                value={cfg.engine.unwanted_extensions.join(', ')}
                onChange={(e) =>
                  setCfg({
                    ...cfg,
                    engine: {
                      ...cfg.engine,
                      unwanted_extensions: e.target.value
                        .split(',')
                        .map((s) => s.trim().replace(/^\./, ''))
                        .filter(Boolean),
                    },
                  })
                }
              />
            </label>
            <label className="flex flex-col gap-1">
              <span style={{ color: 'var(--velo-muted)' }}>Global Archive Passwords (comma-separated)</span>
              <input
                className="velo-input font-mono"
                value={cfg.engine.global_passwords.join(', ')}
                onChange={(e) =>
                  setCfg({
                    ...cfg,
                    engine: {
                      ...cfg.engine,
                      global_passwords: e.target.value
                        .split(',')
                        .map((s) => s.trim())
                        .filter(Boolean),
                    },
                  })
                }
              />
            </label>
            <div className="grid grid-cols-2 gap-2">
              <label className="flex flex-col gap-1">
                <span style={{ color: 'var(--velo-muted)' }}>POSIX File Mode (Linux)</span>
                <input
                  placeholder="e.g. 0664"
                  className="velo-input font-mono"
                  value={cfg.engine.posix_file_mode || ''}
                  onChange={(e) =>
                    setCfg({
                      ...cfg,
                      engine: { ...cfg.engine, posix_file_mode: e.target.value.trim() || null },
                    })
                  }
                />
              </label>
              <label className="flex flex-col gap-1">
                <span style={{ color: 'var(--velo-muted)' }}>POSIX Dir Mode (Linux)</span>
                <input
                  placeholder="e.g. 0775"
                  className="velo-input font-mono"
                  value={cfg.engine.posix_dir_mode || ''}
                  onChange={(e) =>
                    setCfg({
                      ...cfg,
                      engine: { ...cfg.engine, posix_dir_mode: e.target.value.trim() || null },
                    })
                  }
                />
              </label>
            </div>
          </div>
        </div>
      )}

      {tab === 'paths' && (
        <div className="velo-card p-5 grid grid-cols-1 md:grid-cols-2 gap-4 text-xs">
          {([
            ['data_dir', 'Config / SQLite Data Dir'],
            ['incomplete_dir', 'Incomplete / Temp Download Dir (fast SSD recommended)'],
            ['complete_dir', 'Completed Downloads Base Dir'],
            ['nzb_backup_dir', 'NZB Backup Archive Dir (for history retry)'],
            ['scripts_dir', 'Post-Processing Scripts Dir'],
            ['watched_dir', 'Default Watched Folder'],
          ] as const).map(([key, label]) => (
            <label key={key} className="flex flex-col gap-1">
              <span style={{ color: 'var(--velo-muted)' }}>{label}</span>
              <input
                className="velo-input font-mono"
                value={cfg.paths[key]}
                onChange={(e) =>
                  setCfg({ ...cfg, paths: { ...cfg.paths, [key]: e.target.value } })
                }
              />
            </label>
          ))}
        </div>
      )}

      {tab === 'categories' && (
        <div className="space-y-3">
          <div className="flex justify-end gap-2">
            <button
              onClick={() =>
                setCfg({
                  ...cfg,
                  categories: [
                    ...cfg.categories,
                    {
                      name: 'newcat',
                      dir: 'newcat',
                      priority: 0,
                      pp_option: 3,
                      script: null,
                      tags: [],
                      direct_unpack: null,
                      bandwidth_limit_kbps: null,
                      order: cfg.categories.length,
                    },
                  ],
                })
              }
              className="velo-btn !text-xs"
            >
              <Plus className="h-3.5 w-3.5" /> Add Category
            </button>
            <button onClick={saveCats} className="velo-btn velo-btn-primary !text-xs">
              <Save className="h-3.5 w-3.5" /> Save Categories
            </button>
          </div>
          <div className="velo-card overflow-x-auto text-xs">
            <table className="w-full text-left">
              <thead>
                <tr className="border-b" style={{ borderColor: 'var(--velo-border)', color: 'var(--velo-muted)' }}>
                  <th className="p-3">Name</th>
                  <th className="p-3">Folder / Path</th>
                  <th className="p-3">Priority</th>
                  <th className="p-3">Post-Proc</th>
                  <th className="p-3">Script</th>
                  <th className="p-3">Direct-Unpack</th>
                  <th className="p-3" />
                </tr>
              </thead>
              <tbody className="divide-y" style={{ borderColor: 'var(--velo-border)' }}>
                {cfg.categories.map((c, idx) => {
                  const patch = (p: Partial<CategoryConfig>) => {
                    const next = [...cfg.categories];
                    next[idx] = { ...c, ...p };
                    setCfg({ ...cfg, categories: next });
                  };
                  return (
                    <tr key={idx} style={{ borderColor: 'var(--velo-border)' }}>
                      <td className="p-2.5">
                        <input
                          className="velo-input !py-1 w-28"
                          value={c.name}
                          onChange={(e) => patch({ name: e.target.value })}
                        />
                      </td>
                      <td className="p-2.5">
                        <input
                          placeholder="(base complete dir)"
                          className="velo-input !py-1 font-mono w-40"
                          value={c.dir}
                          onChange={(e) => patch({ dir: e.target.value })}
                        />
                      </td>
                      <td className="p-2.5">
                        <select
                          className="velo-input !py-1"
                          value={c.priority}
                          onChange={(e) => patch({ priority: Number(e.target.value) })}
                        >
                          <option value={2}>Force</option>
                          <option value={1}>High</option>
                          <option value={0}>Normal</option>
                          <option value={-1}>Low</option>
                        </select>
                      </td>
                      <td className="p-2.5">
                        <select
                          className="velo-input !py-1"
                          value={c.pp_option}
                          onChange={(e) => patch({ pp_option: Number(e.target.value) })}
                        >
                          <option value={3}>+Delete</option>
                          <option value={2}>+Unpack</option>
                          <option value={1}>+Repair</option>
                          <option value={0}>None</option>
                        </select>
                      </td>
                      <td className="p-2.5">
                        <select
                          className="velo-input !py-1"
                          value={c.script || ''}
                          onChange={(e) => patch({ script: e.target.value || null })}
                        >
                          <option value="">None</option>
                          {scripts.map((s) => (
                            <option key={s} value={s}>
                              {s}
                            </option>
                          ))}
                        </select>
                      </td>
                      <td className="p-2.5">
                        <select
                          className="velo-input !py-1"
                          value={c.direct_unpack === null ? 'auto' : String(c.direct_unpack)}
                          onChange={(e) =>
                            patch({
                              direct_unpack:
                                e.target.value === 'auto' ? null : e.target.value === 'true',
                            })
                          }
                        >
                          <option value="auto">Global</option>
                          <option value="true">Always On</option>
                          <option value="false">Off</option>
                        </select>
                      </td>
                      <td className="p-2.5 text-right">
                        {c.name !== 'default' && (
                          <button
                            onClick={() =>
                              setCfg({
                                ...cfg,
                                categories: cfg.categories.filter((_, i) => i !== idx),
                              })
                            }
                            className="velo-btn velo-btn-danger !p-1"
                          >
                            <Trash2 className="h-3.5 w-3.5" />
                          </button>
                        )}
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        </div>
      )}

      {tab === 'tools' && (
        <div className="space-y-4 text-xs">
          <div className="grid grid-cols-1 md:grid-cols-3 gap-3">
            {tools.map((t) => (
              <div key={t.name} className="velo-card p-4 space-y-1.5">
                <div className="flex items-center justify-between">
                  <span className="font-semibold text-sm font-mono flex items-center gap-1.5">
                    {t.name}
                    {t.version?.toLowerCase().includes('turbo') && (
                      <span
                        className="velo-badge !text-[10px]"
                        style={{
                          backgroundColor: 'rgba(34,211,238,0.16)',
                          color: 'var(--velo-accent)',
                        }}
                      >
                        SIMD Turbo
                      </span>
                    )}
                  </span>
                  {t.available ? (
                    <CheckCircle2 className="h-4 w-4 text-emerald-400" />
                  ) : (
                    <XCircle className="h-4 w-4 text-amber-400" />
                  )}
                </div>
                <div className="font-mono text-[11px] truncate opacity-75">
                  {t.path || 'Not detected in PATH (bundled in Docker)'}
                </div>
                {t.version && (
                  <div className="text-[10px] truncate" style={{ color: 'var(--velo-muted)' }}>
                    {t.version}
                  </div>
                )}
              </div>
            ))}
          </div>
          <div className="velo-card p-5 grid grid-cols-1 md:grid-cols-3 gap-4">
            <label className="flex flex-col gap-1">
              <span style={{ color: 'var(--velo-muted)' }}>Custom `par2` path</span>
              <input
                placeholder="Auto-detect"
                className="velo-input font-mono"
                value={cfg.tools.par2_path || ''}
                onChange={(e) =>
                  setCfg({ ...cfg, tools: { ...cfg.tools, par2_path: e.target.value || null } })
                }
              />
            </label>
            <label className="flex flex-col gap-1">
              <span style={{ color: 'var(--velo-muted)' }}>Custom `unrar` path</span>
              <input
                placeholder="Auto-detect"
                className="velo-input font-mono"
                value={cfg.tools.unrar_path || ''}
                onChange={(e) =>
                  setCfg({ ...cfg, tools: { ...cfg.tools, unrar_path: e.target.value || null } })
                }
              />
            </label>
            <label className="flex flex-col gap-1">
              <span style={{ color: 'var(--velo-muted)' }}>Custom `7z` path</span>
              <input
                placeholder="Auto-detect"
                className="velo-input font-mono"
                value={cfg.tools.sevenzip_path || ''}
                onChange={(e) =>
                  setCfg({ ...cfg, tools: { ...cfg.tools, sevenzip_path: e.target.value || null } })
                }
              />
            </label>
            <label className="flex flex-col gap-1">
              <span style={{ color: 'var(--velo-muted)' }}>PAR2 Memory Limit (MiB)</span>
              <input
                type="number"
                className="velo-input"
                value={cfg.tools.par2_memory_limit_mb}
                onChange={(e) =>
                  setCfg({
                    ...cfg,
                    tools: { ...cfg.tools, par2_memory_limit_mb: Number(e.target.value) },
                  })
                }
              />
            </label>
            <label className="flex flex-col gap-1">
              <span style={{ color: 'var(--velo-muted)' }}>PAR2 Threads (0 = auto)</span>
              <input
                type="number"
                className="velo-input"
                value={cfg.tools.par2_threads}
                onChange={(e) =>
                  setCfg({ ...cfg, tools: { ...cfg.tools, par2_threads: Number(e.target.value) } })
                }
              />
            </label>
            <div className="flex items-end">
              <button
                onClick={async () => {
                  const res = await api.systemTools();
                  setTools(res);
                  onToast('info', 'Re-probed external binaries');
                }}
                className="velo-btn w-full"
              >
                <RefreshCw className="h-3.5 w-3.5" /> Re-Probe Binaries
              </button>
            </div>
          </div>
          <p className="opacity-65">
            Note: yEnc decoding, CRC32 checking, PAR2 packet verification/deobfuscation, and standard ZIP extraction run natively inside VeloNZB in Rust without spawning external processes.
          </p>
        </div>
      )}

      {tab === 'api' && (
        <div className="grid grid-cols-1 lg:grid-cols-2 gap-4 text-xs">
          <div className="velo-card p-5 space-y-4">
            <h2 className="text-sm font-semibold">API Credentials & Security</h2>
            <div className="space-y-2">
              <div style={{ color: 'var(--velo-muted)' }}>Full API Key (for Sonarr / Radarr / Lidarr / Prowlarr)</div>
              <div className="flex gap-2">
                <input readOnly className="velo-input font-mono flex-1" value={cfg.http.api_key} />
                <button onClick={() => copy(cfg.http.api_key, 'API Key')} className="velo-btn">
                  <Copy className="h-3.5 w-3.5" />
                </button>
              </div>
            </div>
            <div className="space-y-2">
              <div style={{ color: 'var(--velo-muted)' }}>NZB-Only Key (addfile / addurl only)</div>
              <div className="flex gap-2">
                <input readOnly className="velo-input font-mono flex-1" value={cfg.http.nzb_key} />
                <button onClick={() => copy(cfg.http.nzb_key, 'NZB Key')} className="velo-btn">
                  <Copy className="h-3.5 w-3.5" />
                </button>
              </div>
            </div>
            <div className="flex gap-2">
              <button
                onClick={async () => {
                  if (!confirm('Rotate both API keys? Update your *arr download clients afterward.')) return;
                  const r = await api.rotateKeys('both');
                  setCfg({ ...cfg, http: { ...cfg.http, api_key: r.api_key, nzb_key: r.nzb_key } });
                  onToast('info', 'Rotated API keys');
                }}
                className="velo-btn"
              >
                <RefreshCw className="h-3.5 w-3.5" /> Rotate Keys
              </button>
            </div>
            <label className="flex items-center gap-2 cursor-pointer pt-2 border-t" style={{ borderColor: 'var(--velo-border)' }}>
              <input
                type="checkbox"
                checked={cfg.http.require_auth_for_ui}
                onChange={(e) =>
                  setCfg({
                    ...cfg,
                    http: { ...cfg.http, require_auth_for_ui: e.target.checked },
                  })
                }
              />
              Require `X-Api-Key` header for Web UI & `/api/v1/*`
            </label>
            <div className="grid grid-cols-2 gap-3">
              <label className="flex flex-col gap-1">
                <span style={{ color: 'var(--velo-muted)' }}>Bind Host (restart)</span>
                <input
                  className="velo-input font-mono"
                  value={cfg.http.host}
                  onChange={(e) => setCfg({ ...cfg, http: { ...cfg.http, host: e.target.value } })}
                />
              </label>
              <label className="flex flex-col gap-1">
                <span style={{ color: 'var(--velo-muted)' }}>Port (restart)</span>
                <input
                  type="number"
                  className="velo-input font-mono"
                  value={cfg.http.port}
                  onChange={(e) =>
                    setCfg({ ...cfg, http: { ...cfg.http, port: Number(e.target.value) } })
                  }
                />
              </label>
            </div>
          </div>

          <div className="velo-card p-5 space-y-3">
            <h2 className="text-sm font-semibold">Drop-in SABnzbd *arr Setup Guide</h2>
            <p style={{ color: 'var(--velo-muted)' }}>
              In <strong>Sonarr, Radarr, Lidarr, Readarr, or Prowlarr</strong>, add a Download Client of type <strong>SABnzbd</strong> with:
            </p>
            <div className="velo-elevated p-3.5 font-mono space-y-1.5 text-[11px]">
              <div><span className="opacity-60">Host:</span> {window.location.hostname} (or <code>velonzb</code> in Docker)</div>
              <div><span className="opacity-60">Port:</span> {cfg.http.port}</div>
              <div><span className="opacity-60">URL Base:</span> {cfg.http.base_path || '(leave blank)'}</div>
              <div><span className="opacity-60">API Endpoint:</span> {window.location.origin}/api</div>
              <div><span className="opacity-60">Compat Version:</span> {cfg.http.sab_compat_version}</div>
              <div><span className="opacity-60">API Key:</span> {cfg.http.api_key}</div>
            </div>
            <p className="opacity-70">
              Supports <code>version</code>, <code>auth</code>, <code>queue</code>, <code>qstatus</code>, <code>history</code>, <code>addfile</code>, <code>addurl</code>, <code>get_cats</code>, <code>get_config</code>, <code>set_config</code>, <code>get_scripts</code>, <code>get_files</code>, <code>pause</code>, <code>resume</code>, <code>speedlimit</code>, <code>set_pause</code>, <code>retry</code>, <code>retry_all</code>, <code>fullstatus</code>, <code>server_stats</code>, and <code>warnings</code>.
            </p>
          </div>

          {/* Account Login & Reverse-Proxy Auth */}
          <div className="velo-card p-5 space-y-3.5">
            <h2 className="text-sm font-semibold">Web UI Account & Reverse-Proxy Auth</h2>
            <p style={{ color: 'var(--velo-muted)' }}>
              Set a PBKDF2-HMAC-SHA256 salted password for cookie-based Web UI login, or trust an SSO proxy header (Authelia, Authentik, Cloudflare Access, Caddy).
            </p>
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-2.5">
              <label className="flex flex-col gap-1">
                <span style={{ color: 'var(--velo-muted)' }}>Admin Username</span>
                <input
                  className="velo-input"
                  value={newAuthUser}
                  onChange={(e) => setNewAuthUser(e.target.value)}
                />
              </label>
              <label className="flex flex-col gap-1">
                <span style={{ color: 'var(--velo-muted)' }}>
                  New Password {cfg.http.auth_password_hash ? '(set)' : '(none)'}
                </span>
                <input
                  type="password"
                  placeholder="Min 6 characters"
                  className="velo-input"
                  value={newAuthPass}
                  onChange={(e) => setNewAuthPass(e.target.value)}
                />
              </label>
            </div>
            <div className="flex flex-wrap gap-2">
              <button
                type="button"
                disabled={newAuthPass.length < 6}
                onClick={async () => {
                  try {
                    await api.authSetPassword({
                      username: newAuthUser,
                      password: newAuthPass,
                      enable_auth: true,
                    });
                    setNewAuthPass('');
                    await load();
                    onToast('success', 'Password saved (PBKDF2-SHA256) & UI login enabled');
                  } catch (e) {
                    onToast('error', e instanceof Error ? e.message : 'Failed setting password');
                  }
                }}
                className="velo-btn velo-btn-primary !py-1 !text-xs"
              >
                Set Password & Lock UI
              </button>
              {cfg.http.auth_password_hash && (
                <button
                  type="button"
                  onClick={async () => {
                    await api.authSetPassword({ clear: true });
                    await load();
                    onToast('info', 'Cleared account password');
                  }}
                  className="velo-btn !py-1 !text-xs"
                >
                  Clear Password
                </button>
              )}
            </div>
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-2.5 pt-2 border-t" style={{ borderColor: 'var(--velo-border)' }}>
              <label className="flex flex-col gap-1">
                <span style={{ color: 'var(--velo-muted)' }}>Trusted Proxy Header (optional)</span>
                <input
                  placeholder="Remote-User or X-Auth-Request-User"
                  className="velo-input font-mono"
                  value={cfg.http.trusted_proxy_header}
                  onChange={(e) =>
                    setCfg({
                      ...cfg,
                      http: { ...cfg.http, trusted_proxy_header: e.target.value },
                    })
                  }
                />
              </label>
              <label className="flex flex-col gap-1">
                <span style={{ color: 'var(--velo-muted)' }}>Session Lifetime (hours)</span>
                <input
                  type="number"
                  min={1}
                  max={8760}
                  className="velo-input"
                  value={cfg.http.session_ttl_hours}
                  onChange={(e) =>
                    setCfg({
                      ...cfg,
                      http: { ...cfg.http, session_ttl_hours: Number(e.target.value) },
                    })
                  }
                />
              </label>
            </div>
            <label className="flex flex-col gap-1">
              <span style={{ color: 'var(--velo-muted)' }}>Allowed Proxy Users (csv, blank = any)</span>
              <input
                placeholder="alice, bob"
                className="velo-input font-mono"
                value={cfg.http.trusted_proxy_users.join(', ')}
                onChange={(e) =>
                  setCfg({
                    ...cfg,
                    http: {
                      ...cfg.http,
                      trusted_proxy_users: e.target.value
                        .split(',')
                        .map((s) => s.trim())
                        .filter(Boolean),
                    },
                  })
                }
              />
            </label>
            <p className="text-[11px] text-amber-300/80">
              Only set a trusted proxy header when VeloNZB is exclusively reachable behind a reverse proxy that strips client-supplied headers.
            </p>
          </div>

          {/* Prometheus /metrics */}
          <div className="velo-card p-5 space-y-3">
            <div className="flex items-center justify-between">
              <h2 className="text-sm font-semibold">Prometheus / Grafana Metrics</h2>
              <a
                href="/metrics"
                target="_blank"
                rel="noreferrer"
                className="text-[11px] hover:underline font-mono"
                style={{ color: 'var(--velo-accent)' }}
              >
                Open /metrics ↗
              </a>
            </div>
            <div className="flex flex-wrap gap-5">
              <label className="flex items-center gap-2 cursor-pointer">
                <input
                  type="checkbox"
                  checked={cfg.http.metrics_enabled}
                  onChange={(e) =>
                    setCfg({ ...cfg, http: { ...cfg.http, metrics_enabled: e.target.checked } })
                  }
                />
                Enable <code>GET /metrics</code>
              </label>
              <label className="flex items-center gap-2 cursor-pointer">
                <input
                  type="checkbox"
                  checked={cfg.http.metrics_require_auth}
                  onChange={(e) =>
                    setCfg({
                      ...cfg,
                      http: { ...cfg.http, metrics_require_auth: e.target.checked },
                    })
                  }
                />
                Require auth for <code>/metrics</code>
              </label>
            </div>
            <pre className="velo-elevated p-3 font-mono text-[11px] overflow-x-auto">
{`scrape_configs:
  - job_name: velonzb
    scrape_interval: 15s
    metrics_path: /metrics
    static_configs:
      - targets: ['${window.location.host}']${
        cfg.http.metrics_require_auth
          ? `\n    authorization:\n      credentials: '${cfg.http.api_key}'`
          : ''
      }`}
            </pre>
            <p className="opacity-70">
              Exports throughput, active connections, RAM article cache usage/flushes, disk write rate, volume free space, CPU/RSS, history totals, and per-server latency/health/circuit-breaker metrics.
            </p>
          </div>
        </div>
      )}

      {tab === 'instances' && (
        <div className="space-y-4 text-xs">
          <div className="velo-card p-5 space-y-4">
            <div className="flex flex-wrap items-center justify-between gap-3">
              <div>
                <h2 className="text-sm font-semibold">Linked VeloNZB Instances (Shared Fleet Dashboard)</h2>
                <p style={{ color: 'var(--velo-muted)' }}>
                  Link sibling containers (such as <span className="font-mono">velonzb-tv</span> and{' '}
                  <span className="font-mono">velonzb-movies</span>) to manage every queue, history,
                  live speed graph, settings page, and fleet-wide self-update from one shared dashboard
                  and browser tab via server-side API proxying.
                </p>
              </div>
              <div className="flex items-center gap-2">
                <button
                  type="button"
                  onClick={() => {
                    const next: SiblingInstanceConfig = {
                      id: `inst-${Date.now()}`,
                      name: 'VeloNZB Movies',
                      url: 'http://velonzb-movies:8080',
                      web_url: '',
                      api_key: '',
                      enabled: true,
                    };
                    setCfg({ ...cfg, instances: [...(cfg.instances || []), next] });
                  }}
                  className="velo-btn"
                >
                  <Plus className="h-3.5 w-3.5" /> Add Instance
                </button>
                <button
                  type="button"
                  onClick={async () => {
                    try {
                      const saved = await api.saveInstances(cfg.instances || []);
                      setCfg({ ...cfg, instances: saved });
                      onConfigSaved();
                      onToast('success', `Saved ${saved.length} linked instance(s)`);
                    } catch (e) {
                      onToast('error', e instanceof Error ? e.message : 'Failed saving instances');
                    }
                  }}
                  className="velo-btn velo-btn-primary"
                >
                  <Save className="h-3.5 w-3.5" /> Save Instances
                </button>
              </div>
            </div>

            <div className="velo-elevated p-3 text-[11px] space-y-1" style={{ color: 'var(--velo-muted)' }}>
              <div>
                <strong>API URL (server-side):</strong> Reachable from this container — e.g.{' '}
                <code className="font-mono">http://velonzb-movies:8080</code> (same Docker network) or{' '}
                <code className="font-mono">http://host.docker.internal:8282</code> (cross-stack Docker Desktop).
              </div>
              <div>
                <strong>Browser URL (optional):</strong> Only used if you click the external pop-out icon
                to open a sibling in a separate browser tab — e.g.{' '}
                <code className="font-mono">http://192.168.1.50:8282</code> or{' '}
                <code className="font-mono">http://localhost:8282</code>. In-tab switching and the
                Shared Fleet Dashboard use the server-side API URL automatically.
              </div>
            </div>

            {(cfg.instances || []).length === 0 ? (
              <div className="velo-elevated p-8 text-center" style={{ color: 'var(--velo-muted)' }}>
                No linked sibling instances yet. Click <strong>Add Instance</strong> to connect another
                VeloNZB container.
              </div>
            ) : (
              <div className="space-y-3">
                {(cfg.instances || []).map((inst, idx) => {
                  const testRes = instanceTestResults[inst.id];
                  const updateInst = (patch: Partial<SiblingInstanceConfig>) => {
                    const copy = [...(cfg.instances || [])];
                    copy[idx] = { ...copy[idx], ...patch };
                    setCfg({ ...cfg, instances: copy });
                  };
                  return (
                    <div
                      key={inst.id}
                      className="velo-elevated p-4 space-y-3 border"
                      style={{ borderColor: 'var(--velo-border)' }}
                    >
                      <div className="grid grid-cols-1 md:grid-cols-2 lg:grid-cols-4 gap-3">
                        <label className="flex flex-col gap-1">
                          <span style={{ color: 'var(--velo-muted)' }}>Display Name</span>
                          <input
                            className="velo-input"
                            placeholder="VeloNZB Movies"
                            value={inst.name}
                            onChange={(e) => updateInst({ name: e.target.value })}
                          />
                        </label>
                        <label className="flex flex-col gap-1">
                          <span style={{ color: 'var(--velo-muted)' }}>API URL (server-side)</span>
                          <input
                            className="velo-input font-mono"
                            placeholder="http://velonzb-movies:8080"
                            value={inst.url}
                            onChange={(e) => updateInst({ url: e.target.value })}
                          />
                        </label>
                        <label className="flex flex-col gap-1">
                          <span style={{ color: 'var(--velo-muted)' }}>Browser URL (optional)</span>
                          <input
                            className="velo-input font-mono"
                            placeholder="http://localhost:8282"
                            value={inst.web_url}
                            onChange={(e) => updateInst({ web_url: e.target.value })}
                          />
                        </label>
                        <label className="flex flex-col gap-1">
                          <span style={{ color: 'var(--velo-muted)' }}>API Key (if auth enabled)</span>
                          <input
                            type="password"
                            className="velo-input font-mono"
                            placeholder="Optional"
                            value={inst.api_key}
                            onChange={(e) => updateInst({ api_key: e.target.value })}
                          />
                        </label>
                      </div>

                      <div className="flex flex-wrap items-center justify-between gap-2">
                        <div className="flex flex-wrap items-center gap-3">
                          <label className="flex items-center gap-1.5 cursor-pointer">
                            <input
                              type="checkbox"
                              checked={inst.enabled}
                              onChange={(e) => updateInst({ enabled: e.target.checked })}
                            />
                            <span>Enabled</span>
                          </label>
                          {testRes && (
                            <span
                              className={`text-[11px] font-medium ${
                                testRes.online ? 'text-emerald-400' : 'text-rose-400'
                              }`}
                            >
                              {testRes.online
                                ? `Online · ${testRes.tab_title || testRes.name} v${testRes.version ?? '?'} · ${testRes.queue_count} queued`
                                : testRes.error || 'Offline'}
                            </span>
                          )}
                        </div>
                        <div className="flex items-center gap-2">
                          <button
                            type="button"
                            disabled={testingInstanceId === inst.id || !inst.url.trim()}
                            onClick={async () => {
                              setTestingInstanceId(inst.id);
                              try {
                                const res = await api.testInstance(inst);
                                setInstanceTestResults((prev) => ({ ...prev, [inst.id]: res }));
                                if (res.online) {
                                  onToast(
                                    'success',
                                    `Connected to ${res.tab_title || inst.name} (v${res.version ?? '?'})`,
                                  );
                                } else {
                                  onToast('error', res.error || 'Connection failed');
                                }
                              } catch (e) {
                                onToast('error', e instanceof Error ? e.message : 'Test failed');
                              } finally {
                                setTestingInstanceId(null);
                              }
                            }}
                            className="velo-btn !py-1 !px-2.5 !text-[11px]"
                          >
                            <RefreshCw
                              className={`h-3 w-3 ${testingInstanceId === inst.id ? 'animate-spin' : ''}`}
                            />
                            Test Connection
                          </button>
                          <button
                            type="button"
                            onClick={() => {
                              setCfg({
                                ...cfg,
                                instances: (cfg.instances || []).filter((_, i) => i !== idx),
                              });
                            }}
                            className="velo-btn velo-btn-danger !py-1 !px-2 !text-[11px]"
                            title="Remove instance"
                          >
                            <Trash2 className="h-3.5 w-3.5" />
                          </button>
                        </div>
                      </div>
                    </div>
                  );
                })}
              </div>
            )}
          </div>
        </div>
      )}

      {tab === 'updates' && (
        <div className="space-y-4 text-xs">
          <div className="velo-card p-5 space-y-4">
            <div className="flex flex-wrap items-start justify-between gap-3">
              <div className="space-y-1">
                <div className="flex flex-wrap items-center gap-2">
                  <h2 className="text-sm font-semibold">Application Updates</h2>
                  <span
                    className="velo-badge !text-[10px] font-mono"
                    style={{ backgroundColor: 'var(--velo-elevated)', color: 'var(--velo-accent)' }}
                  >
                    v{updateStatus?.current_version ?? '0.5.0'}
                  </span>
                  {updateStatus?.running_override ? (
                    <span className="velo-badge !text-[10px] bg-cyan-500/15 text-cyan-300">
                      Self-Updated Binary
                      {updateStatus.image_version ? ` (image v${updateStatus.image_version})` : ''}
                    </span>
                  ) : updateStatus?.image_version ? (
                    <span
                      className="velo-badge !text-[10px]"
                      style={{ backgroundColor: 'var(--velo-elevated)' }}
                    >
                      Docker Image v{updateStatus.image_version}
                    </span>
                  ) : (
                    <span
                      className="velo-badge !text-[10px]"
                      style={{ backgroundColor: 'var(--velo-elevated)' }}
                    >
                      Standalone
                    </span>
                  )}
                </div>
                <p style={{ color: 'var(--velo-muted)' }}>
                  Platform: <span className="font-mono">{updateStatus?.platform ?? 'unknown'}</span>
                  {updateStatus?.expected_asset && (
                    <>
                      {' · '}Asset: <span className="font-mono">{updateStatus.expected_asset}</span>
                    </>
                  )}
                  {updateStatus?.checked_at && (
                    <> · Last checked {formatRelativeTime(updateStatus.checked_at)}</>
                  )}
                </p>
              </div>
              <button
                type="button"
                disabled={
                  checkingUpdates ||
                  (updateStatus != null &&
                    updateStatus.phase !== 'idle' &&
                    updateStatus.phase !== 'error')
                }
                onClick={async () => {
                  setCheckingUpdates(true);
                  try {
                    const st = await api.checkUpdates();
                    setUpdateStatus(st);
                    onConfigSaved();
                    if (st.update_available && st.latest) {
                      onToast('info', `Update available: v${st.latest.version}`);
                    } else {
                      onToast('success', `VeloNZB v${st.current_version} is up to date`);
                    }
                  } catch (e) {
                    onToast('error', e instanceof Error ? e.message : 'Update check failed');
                  } finally {
                    setCheckingUpdates(false);
                  }
                }}
                className="velo-btn"
              >
                <RefreshCw className={`h-3.5 w-3.5 ${checkingUpdates ? 'animate-spin' : ''}`} />
                {checkingUpdates ? 'Checking...' : 'Check Now'}
              </button>
            </div>

            {/* Active progress / status banner */}
            {updateStatus && updateStatus.phase !== 'idle' && (
              <div
                className="velo-elevated p-4 space-y-2.5 border"
                style={{
                  borderColor:
                    updateStatus.phase === 'error'
                      ? 'rgba(244, 63, 94, 0.45)'
                      : 'color-mix(in srgb, var(--velo-accent) 40%, transparent)',
                }}
              >
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div className="flex items-center gap-2 font-semibold">
                    {updateStatus.phase === 'error' ? (
                      <XCircle className="h-4 w-4 text-rose-400" />
                    ) : (
                      <RefreshCw className="h-4 w-4 animate-spin" style={{ color: 'var(--velo-accent)' }} />
                    )}
                    <span className="capitalize">
                      {updateStatus.phase.replace(/_/g, ' ')}
                    </span>
                    {updateStatus.phase === 'downloading' && (
                      <span className="font-mono tabular-nums" style={{ color: 'var(--velo-accent)' }}>
                        {updateStatus.progress_percent.toFixed(0)}%
                      </span>
                    )}
                  </div>
                  {(updateStatus.phase === 'downloading' ||
                    updateStatus.phase === 'waiting_for_idle') && (
                    <button
                      type="button"
                      onClick={async () => {
                        const st = await api.cancelUpdate();
                        setUpdateStatus(st);
                        onToast('info', 'Update cancelled');
                      }}
                      className="velo-btn !py-1 !px-2.5 !text-[11px]"
                    >
                      Cancel
                    </button>
                  )}
                </div>
                {updateStatus.message && (
                  <div
                    className={updateStatus.phase === 'error' ? 'text-rose-300' : ''}
                    style={updateStatus.phase === 'error' ? undefined : { color: 'var(--velo-muted)' }}
                  >
                    {updateStatus.message}
                  </div>
                )}
                {updateStatus.phase === 'downloading' && (
                  <div
                    className="h-2 rounded-full overflow-hidden"
                    style={{ backgroundColor: 'var(--velo-bg)' }}
                  >
                    <div
                      className="h-full transition-all duration-300"
                      style={{
                        width: `${updateStatus.progress_percent}%`,
                        backgroundColor: 'var(--velo-accent)',
                      }}
                    />
                  </div>
                )}
                {updateStatus.phase === 'restarting' && (
                  <div className="text-[11px] text-emerald-300">
                    Reconnecting automatically — this tab will reload onto the updated version once VeloNZB is back up.
                  </div>
                )}
              </div>
            )}

            {/* Update Available Card */}
            {updateStatus?.update_available && updateStatus.latest ? (
              <div
                className="rounded-xl border p-4 space-y-3"
                style={{
                  borderColor: 'color-mix(in srgb, var(--velo-accent) 40%, transparent)',
                  backgroundColor: 'color-mix(in srgb, var(--velo-accent) 7%, transparent)',
                }}
              >
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div className="space-y-0.5">
                    <div className="flex flex-wrap items-center gap-2">
                      <span className="text-sm font-bold text-emerald-300">
                        Update Available: {updateStatus.latest.tag}
                      </span>
                      {updateStatus.latest.prerelease && (
                        <span className="velo-badge !text-[10px] bg-amber-500/20 text-amber-300">
                          Pre-release
                        </span>
                      )}
                      {updateStatus.latest.asset_size && (
                        <span className="text-[11px] tabular-nums" style={{ color: 'var(--velo-muted)' }}>
                          {formatBytes(updateStatus.latest.asset_size)} · SHA-256 verified
                        </span>
                      )}
                    </div>
                    {updateStatus.latest.published_at && (
                      <div className="text-[11px]" style={{ color: 'var(--velo-muted)' }}>
                        Published {formatRelativeTime(updateStatus.latest.published_at)}
                      </div>
                    )}
                  </div>
                  <a
                    href={updateStatus.latest.html_url}
                    target="_blank"
                    rel="noreferrer"
                    className="velo-btn !py-1 !px-2.5 !text-[11px]"
                  >
                    <ExternalLink className="h-3.5 w-3.5" /> View on GitHub
                  </a>
                </div>

                {updateStatus.self_update_supported &&
                updateStatus.latest.asset_url &&
                updateStatus.latest.checksums_url ? (
                  <div className="flex flex-wrap items-center justify-between gap-3 pt-1">
                    <label className="flex items-center gap-2 cursor-pointer">
                      <input
                        type="checkbox"
                        checked={waitForIdle}
                        onChange={(e) => setWaitForIdle(e.target.checked)}
                      />
                      <span>Wait for active downloads &amp; post-processing to finish before restarting</span>
                    </label>
                    <button
                      type="button"
                      disabled={
                        updateStatus.phase !== 'idle' && updateStatus.phase !== 'error'
                      }
                      onClick={async () => {
                        try {
                          const st = await api.applyUpdate(waitForIdle);
                          setUpdateStatus(st);
                          onToast(
                            'info',
                            `Downloading and verifying ${updateStatus.latest?.tag ?? 'update'}...`,
                          );
                        } catch (e) {
                          onToast('error', e instanceof Error ? e.message : 'Failed starting update');
                        }
                      }}
                      className="velo-btn velo-btn-primary"
                    >
                      <ShieldCheck className="h-4 w-4" />
                      Install {updateStatus.latest.tag} &amp; Restart
                    </button>
                  </div>
                ) : (
                  <div className="velo-elevated p-3 space-y-1.5" style={{ color: 'var(--velo-muted)' }}>
                    <div>
                      {updateStatus.self_update_reason ??
                        `Release ${updateStatus.latest.tag} does not include verified binary assets for ${updateStatus.platform} yet (GitHub Actions may still be publishing, or update via Docker pull).`}
                    </div>
                    <div className="flex items-center gap-2 font-mono text-[11px]">
                      <span>docker pull ghcr.io/{cfg.updates.github_repo.toLowerCase()}:latest</span>
                      <button
                        type="button"
                        onClick={() =>
                          copy(
                            `docker pull ghcr.io/${cfg.updates.github_repo.toLowerCase()}:latest`,
                            'docker pull command',
                          )
                        }
                        className="velo-btn !py-0.5 !px-2 !text-[10px]"
                      >
                        <Copy className="h-3 w-3" /> Copy
                      </button>
                    </div>
                  </div>
                )}

                {updateStatus.latest.body && (
                  <div className="space-y-1 pt-1">
                    <div className="font-semibold">Release Notes</div>
                    <pre
                      className="velo-elevated p-3 overflow-auto font-mono text-[11px] max-h-56 whitespace-pre-wrap"
                      style={{ color: 'var(--velo-text)' }}
                    >
                      {updateStatus.latest.body}
                    </pre>
                  </div>
                )}
              </div>
            ) : updateStatus?.latest ? (
              <div className="velo-elevated p-3.5 flex flex-wrap items-center justify-between gap-2">
                <div className="flex items-center gap-2 text-emerald-300 font-medium">
                  <CheckCircle2 className="h-4 w-4" />
                  <span>
                    You&apos;re up to date — running VeloNZB v{updateStatus.current_version} (latest:{' '}
                    {updateStatus.latest.tag})
                  </span>
                </div>
                <a
                  href={updateStatus.latest.html_url}
                  target="_blank"
                  rel="noreferrer"
                  className="velo-btn !py-1 !px-2.5 !text-[11px]"
                >
                  <ExternalLink className="h-3.5 w-3.5" /> Release Notes
                </a>
              </div>
            ) : (
              <div className="velo-elevated p-3.5" style={{ color: 'var(--velo-muted)' }}>
                Click <strong>Check Now</strong> to query GitHub Releases ({cfg.updates.github_repo}).
                {updateStatus?.self_update_reason && (
                  <div className="mt-1 text-[11px] opacity-80">{updateStatus.self_update_reason}</div>
                )}
              </div>
            )}

            {/* Rollback section when an override binary is active */}
            {updateStatus?.can_rollback && (
              <div
                className="pt-3 border-t flex flex-wrap items-center justify-between gap-3"
                style={{ borderColor: 'var(--velo-border)' }}
              >
                <div>
                  <div className="font-semibold">Rollback Previous Version</div>
                  <div style={{ color: 'var(--velo-muted)' }}>
                    Revert from v{updateStatus.current_version} back to{' '}
                    <span className="font-mono">
                      {updateStatus.rollback_version
                        ? `v${updateStatus.rollback_version.replace(/^v/i, '')}`
                        : 'previous binary'}
                    </span>{' '}
                    and restart immediately.
                  </div>
                </div>
                <button
                  type="button"
                  disabled={updateStatus.phase !== 'idle' && updateStatus.phase !== 'error'}
                  onClick={async () => {
                    if (
                      !confirm(
                        `Roll back VeloNZB to ${updateStatus.rollback_version || 'the previous version'} and restart?`,
                      )
                    ) {
                      return;
                    }
                    try {
                      const st = await api.rollbackUpdate();
                      setUpdateStatus(st);
                      onToast('info', 'Rolling back and restarting VeloNZB...');
                    } catch (e) {
                      onToast('error', e instanceof Error ? e.message : 'Rollback failed');
                    }
                  }}
                  className="velo-btn"
                >
                  <RotateCcw className="h-3.5 w-3.5" />
                  Rollback to{' '}
                  {updateStatus.rollback_version
                    ? `v${updateStatus.rollback_version.replace(/^v/i, '')}`
                    : 'Previous'}
                </button>
              </div>
            )}
          </div>

          <div className="velo-card p-5 space-y-4">
            <h3 className="text-sm font-semibold">Update Preferences</h3>
            <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
              <label className="flex flex-col gap-1">
                <span style={{ color: 'var(--velo-muted)' }}>Check Interval (hours, 1–168)</span>
                <input
                  type="number"
                  min={1}
                  max={168}
                  className="velo-input"
                  value={cfg.updates.check_interval_hours}
                  onChange={(e) =>
                    setCfg({
                      ...cfg,
                      updates: {
                        ...cfg.updates,
                        check_interval_hours: Math.max(1, Math.min(168, Number(e.target.value) || 6)),
                      },
                    })
                  }
                />
              </label>
              <label className="flex flex-col gap-1">
                <span style={{ color: 'var(--velo-muted)' }}>GitHub Repository (owner/repo)</span>
                <input
                  className="velo-input font-mono"
                  value={cfg.updates.github_repo}
                  onChange={(e) =>
                    setCfg({
                      ...cfg,
                      updates: { ...cfg.updates, github_repo: e.target.value },
                    })
                  }
                />
              </label>
            </div>
            <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 gap-3 pt-2 border-t" style={{ borderColor: 'var(--velo-border)' }}>
              <label className="flex items-center gap-2 cursor-pointer">
                <input
                  type="checkbox"
                  checked={cfg.updates.check_enabled}
                  onChange={(e) =>
                    setCfg({
                      ...cfg,
                      updates: { ...cfg.updates, check_enabled: e.target.checked },
                    })
                  }
                />
                <span>Check GitHub Releases automatically</span>
              </label>
              <label className="flex items-center gap-2 cursor-pointer">
                <input
                  type="checkbox"
                  checked={cfg.updates.auto_update_on_idle}
                  onChange={(e) =>
                    setCfg({
                      ...cfg,
                      updates: { ...cfg.updates, auto_update_on_idle: e.target.checked },
                    })
                  }
                />
                <span>Auto-install updates when queue &amp; post-proc are idle</span>
              </label>
              <label className="flex items-center gap-2 cursor-pointer">
                <input
                  type="checkbox"
                  checked={cfg.updates.include_prereleases}
                  onChange={(e) =>
                    setCfg({
                      ...cfg,
                      updates: { ...cfg.updates, include_prereleases: e.target.checked },
                    })
                  }
                />
                <span>Include pre-releases (beta / RC)</span>
              </label>
            </div>
            <p className="text-[11px]" style={{ color: 'var(--velo-muted)' }}>
              Verified self-updates download the matching signed-SHA256 Linux binary into{' '}
              <code className="font-mono">/config/bin/velonzb</code>, smoke-test <code className="font-mono">--version</code>,
              and automatically roll back if startup ever fails. Whenever you later pull a newer Docker image, the
              container automatically switches to the newer image binary and cleans up old overrides.
            </p>
          </div>
        </div>
      )}

      {tab === 'bench' && (
        <div className="grid grid-cols-1 lg:grid-cols-2 gap-4 text-xs">
          <div className="velo-card p-5 space-y-4">
            <h2 className="text-sm font-semibold flex items-center gap-2">
              <Gauge className="h-4 w-4" style={{ color: 'var(--velo-accent)' }} />
              Native SIMD yEnc + Hardware CRC32 Benchmark
            </h2>
            <p style={{ color: 'var(--velo-muted)' }}>
              Measures real end-to-end yEnc decoding + IEEE CRC32 validation speed on this server CPU, comparing SIMD vs scalar fallback.
            </p>
            <div className="flex items-center gap-3">
              <select
                className="velo-input"
                value={benchMb}
                onChange={(e) => setBenchMb(Number(e.target.value))}
              >
                <option value={16}>16 MiB payload</option>
                <option value={32}>32 MiB payload</option>
                <option value={64}>64 MiB payload</option>
                <option value={128}>128 MiB payload</option>
              </select>
              <button
                disabled={benchBusy}
                onClick={async () => {
                  setBenchBusy(true);
                  try {
                    const r = await api.runBenchmark(benchMb, true);
                    setBenchRes(r);
                  } finally {
                    setBenchBusy(false);
                  }
                }}
                className="velo-btn velo-btn-primary"
              >
                {benchBusy ? 'Running...' : 'Run Benchmark'}
              </button>
            </div>
            {benchRes && (
              <div className="space-y-3 pt-2">
                <div className="velo-elevated p-3.5 space-y-1">
                  <div className="flex justify-between">
                    <span className="font-semibold" style={{ color: 'var(--velo-accent)' }}>
                      SIMD ({benchRes.simd.backend})
                    </span>
                    <strong className="text-base tabular-nums">
                      {benchRes.simd.throughput_mb_s.toFixed(0)} MiB/s
                    </strong>
                  </div>
                  <div className="opacity-65 tabular-nums">
                    {benchRes.simd.duration_ms.toFixed(2)} ms · CRC32 verified:{' '}
                    {benchRes.simd.crc_verified ? 'PASS' : 'FAIL'}
                  </div>
                </div>
                {benchRes.scalar && (
                  <div className="velo-elevated p-3.5 space-y-1">
                    <div className="flex justify-between">
                      <span className="font-semibold opacity-80">Scalar Baseline</span>
                      <strong className="text-base tabular-nums">
                        {benchRes.scalar.throughput_mb_s.toFixed(0)} MiB/s
                      </strong>
                    </div>
                    <div className="opacity-65 tabular-nums">
                      {benchRes.scalar.duration_ms.toFixed(2)} ms
                      {benchRes.speedup ? ` · SIMD Speedup: ${benchRes.speedup.toFixed(2)}×` : ''}
                    </div>
                  </div>
                )}
              </div>
            )}
          </div>

          <div className="velo-card p-5 space-y-3">
            <div className="flex items-center justify-between">
              <h2 className="text-sm font-semibold">TOML Config Backup / Restore</h2>
              <button
                onClick={async () => {
                  const text = await api.exportConfig();
                  setRawToml(text);
                  onToast('info', 'Loaded current config.toml');
                }}
                className="velo-btn !py-1 !text-xs"
              >
                <Download className="h-3.5 w-3.5" /> Export Current
              </button>
            </div>
            <textarea
              rows={10}
              className="velo-input w-full font-mono text-[11px]"
              placeholder="Click 'Export Current' or paste a VeloNZB config.toml backup..."
              value={rawToml}
              onChange={(e) => setRawToml(e.target.value)}
            />
            <div className="flex justify-end gap-2">
              <button
                disabled={!rawToml.trim()}
                onClick={() => copy(rawToml, 'config.toml')}
                className="velo-btn"
              >
                <Copy className="h-3.5 w-3.5" /> Copy
              </button>
              <button
                disabled={!rawToml.trim()}
                onClick={async () => {
                  if (!confirm('Replace active configuration with this TOML?')) return;
                  try {
                    const updated = await api.importConfig(rawToml);
                    setCfg(updated);
                    onConfigSaved();
                    onToast('success', 'Imported configuration');
                  } catch (e) {
                    onToast('error', e instanceof Error ? e.message : 'Import failed');
                  }
                }}
                className="velo-btn velo-btn-primary"
              >
                Import TOML
              </button>
            </div>
          </div>

          {/* 1-Click Migrate from SABnzbd INI */}
          <div className="lg:col-span-2 velo-card p-5 space-y-3">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div>
                <h2 className="text-sm font-semibold">1-Click Migrate from SABnzbd (`sabnzbd.ini`)</h2>
                <p style={{ color: 'var(--velo-muted)' }}>
                  Upload or paste your existing <code>sabnzbd.ini</code> to migrate servers, categories, tuning, and even reuse your API keys so Sonarr/Radarr connect with zero changes.
                </p>
              </div>
              <label className="velo-btn !py-1 !text-xs cursor-pointer">
                Choose sabnzbd.ini
                <input
                  type="file"
                  accept=".ini,.txt,.cfg"
                  className="hidden"
                  onChange={async (e) => {
                    const file = e.target.files?.[0];
                    if (file) {
                      setSabIni(await file.text());
                      setSabReport(null);
                    }
                  }}
                />
              </label>
            </div>
            <textarea
              rows={6}
              className="velo-input w-full font-mono text-[11px]"
              placeholder="Paste contents of sabnzbd.ini here..."
              value={sabIni}
              onChange={(e) => setSabIni(e.target.value)}
            />
            <div className="flex flex-wrap gap-4">
              {([
                ['import_servers', 'Servers (host, TLS, auth, retention, priority)'],
                ['import_categories', 'Categories'],
                ['import_api_keys', 'Reuse SABnzbd API keys'],
                ['import_misc_tuning', 'Speed limit, cache, direct-unpack'],
                ['import_paths', 'Directory paths (caution inside Docker)'],
                ['replace_existing', 'Replace existing servers/categories'],
              ] as const).map(([key, label]) => (
                <label key={key} className="flex items-center gap-1.5 cursor-pointer">
                  <input
                    type="checkbox"
                    checked={sabOpts[key]}
                    onChange={(e) => setSabOpts({ ...sabOpts, [key]: e.target.checked })}
                  />
                  <span>{label}</span>
                </label>
              ))}
            </div>
            {sabReport && (
              <div className="velo-elevated p-3 text-emerald-300 space-y-1">
                <div className="font-semibold">
                  Migrated {sabReport.servers_imported} server(s) and {sabReport.categories_imported} category(ies)
                  {sabReport.api_keys_imported ? ' · API keys imported' : ''}
                  {sabReport.paths_imported ? ' · Paths imported' : ''}
                </div>
                {sabReport.notes.map((n, i) => (
                  <div key={i} className="text-[11px] opacity-85">• {n}</div>
                ))}
              </div>
            )}
            <div className="flex justify-end">
              <button
                disabled={!sabIni.trim()}
                onClick={async () => {
                  try {
                    const res = await api.importSabnzbdIni(sabIni, sabOpts);
                    setCfg(res.config);
                    setSabReport(res.report);
                    onConfigSaved();
                    onToast(
                      'success',
                      `Imported ${res.report.servers_imported} server(s), ${res.report.categories_imported} category(ies)`,
                    );
                  } catch (e) {
                    onToast('error', e instanceof Error ? e.message : 'SABnzbd import failed');
                  }
                }}
                className="velo-btn velo-btn-primary"
              >
                Import sabnzbd.ini
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
};
