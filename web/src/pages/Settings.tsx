import React, { useEffect, useState } from 'react';
import {
  CheckCircle2,
  Copy,
  Cpu,
  Download,
  Folder,
  Gauge,
  KeyRound,
  Plus,
  RefreshCw,
  Save,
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
  SabImportReport,
  YencBenchmarkResult,
} from '../api/types';

interface Props {
  onConfigSaved: () => void;
  onToast: (kind: 'success' | 'error' | 'info', msg: string) => void;
}

export const Settings: React.FC<Props> = ({ onConfigSaved, onToast }) => {
  const [tab, setTab] = useState<'engine' | 'paths' | 'categories' | 'tools' | 'api' | 'bench'>('engine');
  const [cfg, setCfg] = useState<AppConfig | null>(null);
  const [tools, setTools] = useState<ExternalToolStatus[]>([]);
  const [scripts, setScripts] = useState<string[]>([]);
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
      const [c, t, sc] = await Promise.all([
        api.getConfig(),
        api.systemTools(),
        api.systemScripts(),
      ]);
      setCfg(c);
      setNewAuthUser(c.http.auth_username || 'admin');
      setTools(t);
      setScripts(sc);
    } catch (e) {
      onToast('error', e instanceof Error ? e.message : 'Failed loading config');
    }
  };

  useEffect(() => {
    load();
  }, []);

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
        {tab !== 'categories' && tab !== 'bench' && (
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
          ['bench', 'Benchmark & Backup', Gauge],
        ] as const).map(([id, label, Icon]) => (
          <button
            key={id}
            onClick={() => setTab(id)}
            className={`velo-btn !text-xs ${tab === id ? 'velo-btn-primary' : ''}`}
          >
            <Icon className="h-3.5 w-3.5" /> {label}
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
