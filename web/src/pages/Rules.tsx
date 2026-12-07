import React, { useEffect, useState } from 'react';
import {
  ArrowDown,
  ArrowUp,
  CheckCircle2,
  Filter,
  FlaskConical,
  Plus,
  Save,
  Sparkles,
  Trash2,
  XCircle,
} from 'lucide-react';
import { api } from '../api/client';
import type { CategoryConfig, RuleAction, RuleCondition, RuleConfig, RuleOutcome } from '../api/types';

interface Props {
  categories: CategoryConfig[];
  scripts: string[];
  onToast: (kind: 'success' | 'error' | 'info', msg: string) => void;
}

const CONDITION_TYPES: { value: RuleCondition['type']; label: string }[] = [
  { value: 'name_regex', label: 'Name matches regex' },
  { value: 'subject_regex', label: 'Subject matches regex' },
  { value: 'poster_regex', label: 'Poster matches regex' },
  { value: 'group_regex', label: 'Newsgroup matches regex' },
  { value: 'category_equals', label: 'Category equals' },
  { value: 'size_min_mb', label: 'Size >= (MiB)' },
  { value: 'size_max_mb', label: 'Size <= (MiB)' },
  { value: 'age_min_days', label: 'Age >= (days)' },
  { value: 'age_max_days', label: 'Age <= (days)' },
  { value: 'has_extension', label: 'Contains extension' },
  { value: 'has_par2', label: 'Has PAR2 files' },
  { value: 'is_passworded', label: 'Is passworded' },
  { value: 'source_equals', label: 'Source equals' },
  { value: 'file_count_min', label: 'File count >=' },
];

const ACTION_TYPES: { value: string; label: string }[] = [
  { value: 'set_category', label: 'Set category' },
  { value: 'add_tag', label: 'Add tag' },
  { value: 'set_priority', label: 'Set priority' },
  { value: 'pause', label: 'Add paused' },
  { value: 'reject', label: 'Reject NZB' },
  { value: 'set_script', label: 'Set post-proc script' },
  { value: 'set_post_proc', label: 'Set post-proc level' },
  { value: 'set_direct_unpack', label: 'Set Direct-Unpack' },
  { value: 'set_output_dir', label: 'Override output dir' },
  { value: 'set_password', label: 'Set archive password' },
  { value: 'set_bandwidth_cap_kbps', label: 'Set bandwidth cap (KB/s)' },
  { value: 'rename_regex', label: 'Rename via regex' },
];

function defaultCondition(type: RuleCondition['type']): RuleCondition {
  switch (type) {
    case 'name_regex':
    case 'subject_regex':
    case 'poster_regex':
    case 'group_regex':
      return { type, pattern: '' };
    case 'category_equals':
      return { type, category: 'default' };
    case 'size_min_mb':
      return { type, mb: 500 };
    case 'size_max_mb':
      return { type, mb: 50 };
    case 'age_min_days':
    case 'age_max_days':
      return { type, days: 30 };
    case 'has_extension':
      return { type, extension: 'exe' };
    case 'has_par2':
    case 'is_passworded':
      return { type, value: true };
    case 'source_equals':
      return { type, source: 'sab_api' };
    case 'file_count_min':
      return { type, count: 10 };
  }
}

function defaultAction(type: string): RuleAction {
  switch (type) {
    case 'set_category':
      return { type: 'set_category', category: 'movies' };
    case 'add_tag':
      return { type: 'add_tag', tag: 'auto' };
    case 'set_priority':
      return { type: 'set_priority', priority: 1 };
    case 'pause':
      return { type: 'pause' };
    case 'reject':
      return { type: 'reject', reason: 'Rejected by custom rule' };
    case 'set_script':
      return { type: 'set_script', script: '' };
    case 'set_post_proc':
      return { type: 'set_post_proc', pp_option: 3 };
    case 'set_direct_unpack':
      return { type: 'set_direct_unpack', enabled: true };
    case 'set_output_dir':
      return { type: 'set_output_dir', dir: '' };
    case 'set_password':
      return { type: 'set_password', password: '' };
    case 'set_bandwidth_cap_kbps':
      return { type: 'set_bandwidth_cap_kbps', kbps: 20480 };
    case 'rename_regex':
      return { type: 'rename_regex', pattern: '', replacement: '' };
    default:
      return { type: 'pause' };
  }
}

const TEMPLATES: { label: string; rule: Omit<RuleConfig, 'id' | 'order' | 'hit_count'> }[] = [
  {
    label: 'Reject Passworded',
    rule: {
      name: 'Reject Password-Protected Releases',
      enabled: true,
      match_mode: 'all',
      stop_on_match: true,
      conditions: [{ type: 'is_passworded', value: true }],
      actions: [{ type: 'reject', reason: 'Password-protected archives disallowed' }],
    },
  },
  {
    label: 'Prioritize 4K HDR',
    rule: {
      name: 'Tag & Boost 4K HDR Releases',
      enabled: true,
      match_mode: 'all',
      stop_on_match: false,
      conditions: [{ type: 'name_regex', pattern: '(?i)\\b(2160p|4K|UHD)\\b' }],
      actions: [
        { type: 'add_tag', tag: '4k' },
        { type: 'set_priority', priority: 1 },
        { type: 'set_direct_unpack', enabled: true },
      ],
    },
  },
  {
    label: 'Pause Huge >50GB',
    rule: {
      name: 'Pause Releases Over 50 GiB',
      enabled: true,
      match_mode: 'all',
      stop_on_match: false,
      conditions: [{ type: 'size_min_mb', mb: 51200 }],
      actions: [{ type: 'pause' }, { type: 'add_tag', tag: 'large' }],
    },
  },
  {
    label: 'Route Linux ISOs',
    rule: {
      name: 'Auto-Route Linux ISOs to Software',
      enabled: true,
      match_mode: 'any',
      stop_on_match: false,
      conditions: [
        { type: 'group_regex', pattern: '(?i)alt\\.binaries\\.linux' },
        { type: 'name_regex', pattern: '(?i)\\b(ubuntu|debian|fedora|archlinux)\\b' },
      ],
      actions: [
        { type: 'set_category', category: 'software' },
        { type: 'add_tag', tag: 'linux' },
      ],
    },
  },
];

export const Rules: React.FC<Props> = ({ categories, scripts, onToast }) => {
  const [rules, setRules] = useState<RuleConfig[]>([]);
  const [dirty, setDirty] = useState(false);
  const [simName, setSimName] = useState('Example.Movie.2026.2160p.WEB-DL.HDR');
  const [simCat, setSimCat] = useState('default');
  const [simSizeMb, setSimSizeMb] = useState(14500);
  const [simAgeDays, setSimAgeDays] = useState(3);
  const [simGroup, setSimGroup] = useState('alt.binaries.movies');
  const [simExts, setSimExts] = useState('rar, par2, nfo');
  const [simHasPar2, setSimHasPar2] = useState(true);
  const [simPassworded, setSimPassworded] = useState(false);
  const [simResult, setSimResult] = useState<RuleOutcome | null>(null);

  useEffect(() => {
    api.getRules().then(setRules).catch((e) => onToast('error', String(e)));
  }, []);

  const update = (next: RuleConfig[]) => {
    setRules(next);
    setDirty(true);
  };

  const saveAll = async () => {
    try {
      const saved = await api.saveRules(rules);
      setRules(saved);
      setDirty(false);
      onToast('success', 'Rules saved');
    } catch (e) {
      onToast('error', e instanceof Error ? e.message : 'Failed saving rules');
    }
  };

  const addBlank = () => {
    update([
      ...rules,
      {
        id: crypto.randomUUID(),
        name: 'New Automation Rule',
        enabled: true,
        order: rules.length,
        match_mode: 'all',
        stop_on_match: false,
        conditions: [{ type: 'name_regex', pattern: '' }],
        actions: [{ type: 'add_tag', tag: 'matched' }],
        hit_count: 0,
      },
    ]);
  };

  const runDryRun = async () => {
    if (dirty) {
      await saveAll();
    }
    try {
      const out = await api.testRules({
        name: simName,
        subjects: [simName],
        poster: 'poster@usenet',
        groups: simGroup
          .split(',')
          .map((g) => g.trim())
          .filter(Boolean),
        category: simCat,
        size_bytes: Math.round(simSizeMb * 1024 * 1024),
        age_days: simAgeDays,
        extensions: simExts
          .split(',')
          .map((e) => e.trim().replace(/^\./, ''))
          .filter(Boolean),
        has_par2: simHasPar2,
        is_passworded: simPassworded,
        source: 'sab_api',
        file_count: 24,
      });
      setSimResult(out);
    } catch (e) {
      onToast('error', e instanceof Error ? e.message : 'Simulation failed');
    }
  };

  const move = (idx: number, dir: -1 | 1) => {
    const target = idx + dir;
    if (target < 0 || target >= rules.length) return;
    const next = [...rules];
    const [m] = next.splice(idx, 1);
    next.splice(target, 0, m);
    update(next);
  };

  return (
    <div className="space-y-5">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h1 className="text-xl font-bold tracking-tight">Custom Rule Engine</h1>
          <p className="text-xs" style={{ color: 'var(--velo-muted)' }}>
            Evaluated in top-to-bottom order on every NZB from *arr API, RSS feeds, watched folders, and manual uploads
          </p>
        </div>
        <div className="flex items-center gap-2">
          <button onClick={addBlank} className="velo-btn">
            <Plus className="h-4 w-4" /> New Rule
          </button>
          <button
            onClick={saveAll}
            disabled={!dirty}
            className="velo-btn velo-btn-primary"
          >
            <Save className="h-4 w-4" /> {dirty ? 'Save Rules*' : 'Saved'}
          </button>
        </div>
      </div>

      {/* Quick preset templates */}
      <div className="flex flex-wrap items-center gap-2 text-xs">
        <span className="flex items-center gap-1 font-medium" style={{ color: 'var(--velo-muted)' }}>
          <Sparkles className="h-3.5 w-3.5" style={{ color: 'var(--velo-accent)' }} />
          Quick Templates:
        </span>
        {TEMPLATES.map((t) => (
          <button
            key={t.label}
            onClick={() =>
              update([
                ...rules,
                { ...t.rule, id: crypto.randomUUID(), order: rules.length, hit_count: 0 },
              ])
            }
            className="velo-btn !py-1 !px-2.5 !text-xs"
          >
            + {t.label}
          </button>
        ))}
      </div>

      <div className="grid grid-cols-1 xl:grid-cols-12 gap-5">
        <div className="xl:col-span-8 space-y-3">
          {rules.length === 0 ? (
            <div className="velo-card py-14 text-center text-sm" style={{ color: 'var(--velo-muted)' }}>
              <Filter className="h-8 w-8 mx-auto mb-2 opacity-35" />
              No rules configured. Add a rule or start from a template above.
            </div>
          ) : (
            rules.map((rule, rIdx) => (
              <div
                key={rule.id}
                className={`velo-card p-4 space-y-3 text-xs ${!rule.enabled ? 'opacity-65' : ''}`}
              >
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div className="flex items-center gap-2 flex-1 min-w-52">
                    <input
                      type="checkbox"
                      checked={rule.enabled}
                      onChange={(e) => {
                        const n = [...rules];
                        n[rIdx] = { ...rule, enabled: e.target.checked };
                        update(n);
                      }}
                    />
                    <input
                      className="velo-input font-semibold flex-1 !py-1"
                      value={rule.name}
                      onChange={(e) => {
                        const n = [...rules];
                        n[rIdx] = { ...rule, name: e.target.value };
                        update(n);
                      }}
                    />
                    <span
                      className="velo-badge tabular-nums shrink-0"
                      style={{ backgroundColor: 'var(--velo-elevated)', color: 'var(--velo-muted)' }}
                    >
                      {rule.hit_count} hits
                    </span>
                  </div>

                  <div className="flex items-center gap-1.5">
                    <select
                      className="velo-input !py-1 !text-xs"
                      value={rule.match_mode}
                      onChange={(e) => {
                        const n = [...rules];
                        n[rIdx] = { ...rule, match_mode: e.target.value as 'all' | 'any' };
                        update(n);
                      }}
                    >
                      <option value="all">Match ALL</option>
                      <option value="any">Match ANY</option>
                    </select>
                    <label className="flex items-center gap-1 px-2 cursor-pointer" title="Stop evaluating subsequent rules if matched">
                      <input
                        type="checkbox"
                        checked={rule.stop_on_match}
                        onChange={(e) => {
                          const n = [...rules];
                          n[rIdx] = { ...rule, stop_on_match: e.target.checked };
                          update(n);
                        }}
                      />
                      Stop
                    </label>
                    <button onClick={() => move(rIdx, -1)} disabled={rIdx === 0} className="velo-btn !p-1">
                      <ArrowUp className="h-3.5 w-3.5" />
                    </button>
                    <button
                      onClick={() => move(rIdx, 1)}
                      disabled={rIdx === rules.length - 1}
                      className="velo-btn !p-1"
                    >
                      <ArrowDown className="h-3.5 w-3.5" />
                    </button>
                    <button
                      onClick={() => update(rules.filter((_, i) => i !== rIdx))}
                      className="velo-btn velo-btn-danger !p-1"
                    >
                      <Trash2 className="h-3.5 w-3.5" />
                    </button>
                  </div>
                </div>

                {/* Conditions */}
                <div className="space-y-1.5 pl-2 border-l-2" style={{ borderColor: 'var(--velo-accent)' }}>
                  <div className="flex items-center justify-between">
                    <span className="font-semibold uppercase text-[10px] tracking-wider" style={{ color: 'var(--velo-accent)' }}>
                      IF ({rule.match_mode.toUpperCase()})
                    </span>
                    <button
                      onClick={() => {
                        const n = [...rules];
                        n[rIdx] = {
                          ...rule,
                          conditions: [...rule.conditions, defaultCondition('name_regex')],
                        };
                        update(n);
                      }}
                      className="text-[11px] hover:underline cursor-pointer"
                      style={{ color: 'var(--velo-accent)' }}
                    >
                      + Add condition
                    </button>
                  </div>
                  {rule.conditions.map((cond, cIdx) => {
                    const patchCond = (nextC: RuleCondition) => {
                      const n = [...rules];
                      const cs = [...rule.conditions];
                      cs[cIdx] = nextC;
                      n[rIdx] = { ...rule, conditions: cs };
                      update(n);
                    };
                    return (
                      <div key={cIdx} className="flex flex-wrap items-center gap-1.5">
                        <select
                          className="velo-input !py-1 !text-xs"
                          value={cond.type}
                          onChange={(e) => patchCond(defaultCondition(e.target.value as RuleCondition['type']))}
                        >
                          {CONDITION_TYPES.map((ct) => (
                            <option key={ct.value} value={ct.value}>
                              {ct.label}
                            </option>
                          ))}
                        </select>

                        {'pattern' in cond && (
                          <input
                            placeholder="Regex pattern e.g. (?i)2160p"
                            className="velo-input !py-1 font-mono flex-1 min-w-44"
                            value={cond.pattern}
                            onChange={(e) => patchCond({ ...cond, pattern: e.target.value })}
                          />
                        )}
                        {'category' in cond && (
                          <select
                            className="velo-input !py-1"
                            value={cond.category}
                            onChange={(e) => patchCond({ ...cond, category: e.target.value })}
                          >
                            {categories.map((c) => (
                              <option key={c.name} value={c.name}>
                                {c.name}
                              </option>
                            ))}
                          </select>
                        )}
                        {'mb' in cond && (
                          <input
                            type="number"
                            min={0}
                            className="velo-input !py-1 w-28"
                            value={cond.mb}
                            onChange={(e) => patchCond({ ...cond, mb: Number(e.target.value) })}
                          />
                        )}
                        {'days' in cond && (
                          <input
                            type="number"
                            min={0}
                            step="0.5"
                            className="velo-input !py-1 w-24"
                            value={cond.days}
                            onChange={(e) => patchCond({ ...cond, days: Number(e.target.value) })}
                          />
                        )}
                        {'extension' in cond && (
                          <input
                            placeholder="exe, iso, mkv"
                            className="velo-input !py-1 w-32 font-mono"
                            value={cond.extension}
                            onChange={(e) => patchCond({ ...cond, extension: e.target.value })}
                          />
                        )}
                        {'value' in cond && (
                          <select
                            className="velo-input !py-1"
                            value={String(cond.value)}
                            onChange={(e) => patchCond({ ...cond, value: e.target.value === 'true' })}
                          >
                            <option value="true">True</option>
                            <option value="false">False</option>
                          </select>
                        )}
                        {'source' in cond && (
                          <input
                            placeholder="sab_api, manual, watched_folder"
                            className="velo-input !py-1 w-44"
                            value={cond.source}
                            onChange={(e) => patchCond({ ...cond, source: e.target.value })}
                          />
                        )}
                        {'count' in cond && (
                          <input
                            type="number"
                            min={1}
                            className="velo-input !py-1 w-24"
                            value={cond.count}
                            onChange={(e) => patchCond({ ...cond, count: Number(e.target.value) })}
                          />
                        )}

                        <button
                          onClick={() => {
                            const n = [...rules];
                            n[rIdx] = {
                              ...rule,
                              conditions: rule.conditions.filter((_, i) => i !== cIdx),
                            };
                            update(n);
                          }}
                          className="opacity-50 hover:opacity-100 cursor-pointer px-1"
                        >
                          ×
                        </button>
                      </div>
                    );
                  })}
                </div>

                {/* Actions */}
                <div className="space-y-1.5 pl-2 border-l-2" style={{ borderColor: 'var(--velo-accent-2)' }}>
                  <div className="flex items-center justify-between">
                    <span className="font-semibold uppercase text-[10px] tracking-wider" style={{ color: 'var(--velo-accent-2)' }}>
                      THEN
                    </span>
                    <button
                      onClick={() => {
                        const n = [...rules];
                        n[rIdx] = {
                          ...rule,
                          actions: [...rule.actions, defaultAction('add_tag')],
                        };
                        update(n);
                      }}
                      className="text-[11px] hover:underline cursor-pointer"
                      style={{ color: 'var(--velo-accent-2)' }}
                    >
                      + Add action
                    </button>
                  </div>
                  {rule.actions.map((act, aIdx) => {
                    const patchAct = (nextA: RuleAction) => {
                      const n = [...rules];
                      const as = [...rule.actions];
                      as[aIdx] = nextA;
                      n[rIdx] = { ...rule, actions: as };
                      update(n);
                    };
                    return (
                      <div key={aIdx} className="flex flex-wrap items-center gap-1.5">
                        <select
                          className="velo-input !py-1 !text-xs"
                          value={act.type}
                          onChange={(e) => patchAct(defaultAction(e.target.value))}
                        >
                          {ACTION_TYPES.map((at) => (
                            <option key={at.value} value={at.value}>
                              {at.label}
                            </option>
                          ))}
                        </select>

                        {act.type === 'set_category' && (
                          <select
                            className="velo-input !py-1"
                            value={act.category}
                            onChange={(e) => patchAct({ type: 'set_category', category: e.target.value })}
                          >
                            {categories.map((c) => (
                              <option key={c.name} value={c.name}>
                                {c.name}
                              </option>
                            ))}
                          </select>
                        )}
                        {act.type === 'add_tag' && (
                          <input
                            className="velo-input !py-1 w-36"
                            value={act.tag}
                            onChange={(e) => patchAct({ type: 'add_tag', tag: e.target.value })}
                          />
                        )}
                        {act.type === 'set_priority' && (
                          <select
                            className="velo-input !py-1"
                            value={act.priority}
                            onChange={(e) => patchAct({ type: 'set_priority', priority: Number(e.target.value) })}
                          >
                            <option value={2}>Force</option>
                            <option value={1}>High</option>
                            <option value={0}>Normal</option>
                            <option value={-1}>Low</option>
                            <option value={-2}>Paused</option>
                          </select>
                        )}
                        {act.type === 'reject' && (
                          <input
                            placeholder="Rejection reason"
                            className="velo-input !py-1 flex-1 min-w-44"
                            value={act.reason}
                            onChange={(e) => patchAct({ type: 'reject', reason: e.target.value })}
                          />
                        )}
                        {act.type === 'set_script' && (
                          <select
                            className="velo-input !py-1"
                            value={act.script}
                            onChange={(e) => patchAct({ type: 'set_script', script: e.target.value })}
                          >
                            <option value="">Select script...</option>
                            {scripts.map((s) => (
                              <option key={s} value={s}>
                                {s}
                              </option>
                            ))}
                          </select>
                        )}
                        {(act.type === 'set_post_proc' || act.type === 'set_pp_option') && (
                          <select
                            className="velo-input !py-1"
                            value={act.pp_option}
                            onChange={(e) => patchAct({ type: 'set_post_proc', pp_option: Number(e.target.value) })}
                          >
                            <option value={3}>+Delete</option>
                            <option value={2}>+Unpack</option>
                            <option value={1}>+Repair</option>
                            <option value={0}>Download Only</option>
                          </select>
                        )}
                        {act.type === 'set_direct_unpack' && (
                          <select
                            className="velo-input !py-1"
                            value={String(act.enabled)}
                            onChange={(e) => patchAct({ type: 'set_direct_unpack', enabled: e.target.value === 'true' })}
                          >
                            <option value="true">Enabled</option>
                            <option value="false">Disabled</option>
                          </select>
                        )}
                        {act.type === 'set_output_dir' && (
                          <input
                            placeholder="/downloads/custom"
                            className="velo-input !py-1 flex-1 font-mono"
                            value={act.dir}
                            onChange={(e) => patchAct({ type: 'set_output_dir', dir: e.target.value })}
                          />
                        )}
                        {act.type === 'set_password' && (
                          <input
                            placeholder="Archive password"
                            className="velo-input !py-1 w-40"
                            value={act.password}
                            onChange={(e) => patchAct({ type: 'set_password', password: e.target.value })}
                          />
                        )}
                        {act.type === 'set_bandwidth_cap_kbps' && (
                          <input
                            type="number"
                            className="velo-input !py-1 w-28"
                            value={act.kbps}
                            onChange={(e) => patchAct({ type: 'set_bandwidth_cap_kbps', kbps: Number(e.target.value) })}
                          />
                        )}
                        {act.type === 'rename_regex' && (
                          <>
                            <input
                              placeholder="Find regex"
                              className="velo-input !py-1 font-mono w-36"
                              value={act.pattern}
                              onChange={(e) => patchAct({ ...act, pattern: e.target.value })}
                            />
                            <span>→</span>
                            <input
                              placeholder="Replacement"
                              className="velo-input !py-1 font-mono w-32"
                              value={act.replacement}
                              onChange={(e) => patchAct({ ...act, replacement: e.target.value })}
                            />
                          </>
                        )}
                        <button
                          onClick={() => {
                            const n = [...rules];
                            n[rIdx] = {
                              ...rule,
                              actions: rule.actions.filter((_, i) => i !== aIdx),
                            };
                            update(n);
                          }}
                          className="opacity-50 hover:opacity-100 cursor-pointer px-1"
                        >
                          ×
                        </button>
                      </div>
                    );
                  })}
                </div>
              </div>
            ))
          )}
        </div>

        {/* Live Dry-Run Simulator */}
        <div className="xl:col-span-4">
          <div className="velo-card p-4 space-y-3 text-xs sticky top-4">
            <div className="flex items-center gap-2 font-semibold text-sm">
              <FlaskConical className="h-4 w-4" style={{ color: 'var(--velo-accent)' }} />
              Live Rule Simulator
            </div>
            <p style={{ color: 'var(--velo-muted)' }}>
              Test an imaginary NZB against your enabled rules without queueing anything.
            </p>
            <label className="flex flex-col gap-1">
              <span style={{ color: 'var(--velo-muted)' }}>Release Name</span>
              <input className="velo-input" value={simName} onChange={(e) => setSimName(e.target.value)} />
            </label>
            <div className="grid grid-cols-2 gap-2">
              <label className="flex flex-col gap-1">
                <span style={{ color: 'var(--velo-muted)' }}>Initial Category</span>
                <select className="velo-input" value={simCat} onChange={(e) => setSimCat(e.target.value)}>
                  {categories.map((c) => (
                    <option key={c.name} value={c.name}>
                      {c.name}
                    </option>
                  ))}
                </select>
              </label>
              <label className="flex flex-col gap-1">
                <span style={{ color: 'var(--velo-muted)' }}>Size (MiB)</span>
                <input
                  type="number"
                  className="velo-input"
                  value={simSizeMb}
                  onChange={(e) => setSimSizeMb(Number(e.target.value))}
                />
              </label>
              <label className="flex flex-col gap-1">
                <span style={{ color: 'var(--velo-muted)' }}>Age (days)</span>
                <input
                  type="number"
                  className="velo-input"
                  value={simAgeDays}
                  onChange={(e) => setSimAgeDays(Number(e.target.value))}
                />
              </label>
              <label className="flex flex-col gap-1">
                <span style={{ color: 'var(--velo-muted)' }}>Extensions</span>
                <input
                  className="velo-input font-mono"
                  value={simExts}
                  onChange={(e) => setSimExts(e.target.value)}
                />
              </label>
            </div>
            <label className="flex flex-col gap-1">
              <span style={{ color: 'var(--velo-muted)' }}>Newsgroup(s)</span>
              <input
                className="velo-input font-mono"
                value={simGroup}
                onChange={(e) => setSimGroup(e.target.value)}
              />
            </label>
            <div className="flex gap-4">
              <label className="flex items-center gap-1.5 cursor-pointer">
                <input
                  type="checkbox"
                  checked={simHasPar2}
                  onChange={(e) => setSimHasPar2(e.target.checked)}
                />
                Has PAR2
              </label>
              <label className="flex items-center gap-1.5 cursor-pointer">
                <input
                  type="checkbox"
                  checked={simPassworded}
                  onChange={(e) => setSimPassworded(e.target.checked)}
                />
                Passworded
              </label>
            </div>
            <button onClick={runDryRun} className="velo-btn velo-btn-primary w-full">
              Run Dry-Run Simulation
            </button>

            {simResult && (
              <div className="velo-elevated p-3 space-y-2 mt-2">
                {simResult.rejected ? (
                  <div className="text-rose-400 font-semibold">
                    REJECTED by {simResult.rejected[0]}: {simResult.rejected[1]}
                  </div>
                ) : simResult.matched_rule_names.length > 0 ? (
                  <div className="text-emerald-400 font-semibold">
                    Matched {simResult.matched_rule_names.length} rule(s)
                  </div>
                ) : (
                  <div style={{ color: 'var(--velo-muted)' }}>No enabled rules matched.</div>
                )}

                <div className="space-y-1 text-[11px]">
                  {simResult.category && <div>Category → <strong>{simResult.category}</strong></div>}
                  {simResult.new_name && <div>Renamed → <strong className="font-mono">{simResult.new_name}</strong></div>}
                  {simResult.priority !== null && <div>Priority → <strong>{simResult.priority}</strong></div>}
                  {simResult.paused && <div className="text-amber-400">Added Paused</div>}
                  {simResult.direct_unpack !== null && (
                    <div>Direct-Unpack → <strong>{String(simResult.direct_unpack)}</strong></div>
                  )}
                  {simResult.tags.length > 0 && (
                    <div>Tags → <strong>{simResult.tags.map((t) => `#${t}`).join(' ')}</strong></div>
                  )}
                </div>

                <div className="space-y-1 pt-2 border-t" style={{ borderColor: 'var(--velo-border)' }}>
                  {simResult.traces.map((tr) => (
                    <div key={tr.rule_id} className="flex items-center justify-between gap-2">
                      <span className="flex items-center gap-1.5 truncate">
                        {tr.matched ? (
                          <CheckCircle2 className="h-3.5 w-3.5 text-emerald-400 shrink-0" />
                        ) : (
                          <XCircle className="h-3.5 w-3.5 opacity-35 shrink-0" />
                        )}
                        <span className={!tr.enabled ? 'line-through opacity-50' : ''}>
                          {tr.rule_name}
                        </span>
                      </span>
                      <span className="font-mono text-[10px] opacity-70">
                        {tr.error ? 'ERR' : tr.condition_results.map((b) => (b ? '✓' : '·')).join('')}
                      </span>
                    </div>
                  ))}
                </div>
              </div>
            )}
          </div>
        </div>
      </div>
    </div>
  );
};
