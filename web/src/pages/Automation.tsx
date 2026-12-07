import React, { useEffect, useState } from 'react';
import {
  Bell,
  Clock,
  Eye,
  FolderSearch,
  Plus,
  RefreshCw,
  Rss,
  Save,
  Send,
  Sparkles,
  Trash2,
  X,
} from 'lucide-react';
import { api } from '../api/client';
import type {
  CategoryConfig,
  RssFeedConfig,
  RssFeedStatus,
  RssItem,
  ScheduleAction,
  ScheduleRuleConfig,
  SorterConfig,
  SorterKind,
  SorterPreviewResult,
  WatchedFolderConfig,
  WebhookConfig,
  WebhookEvent,
  WebhookProvider,
} from '../api/types';
import { formatBytes, formatRelativeTime } from '../utils/format';

interface Props {
  categories: CategoryConfig[];
  onToast: (kind: 'success' | 'error' | 'info', msg: string) => void;
}

const DAYS = ['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun'];
const WEBHOOK_EVENTS: WebhookEvent[] = [
  'job_added',
  'job_completed',
  'job_failed',
  'job_rejected',
  'repair_started',
  'direct_unpack_done',
  'disk_low',
  'server_down',
  'queue_empty',
  'rss_matched',
];

export const Automation: React.FC<Props> = ({ categories, onToast }) => {
  const [tab, setTab] = useState<'rss' | 'schedule' | 'webhooks' | 'watched' | 'sorters'>('rss');
  const [feeds, setFeeds] = useState<RssFeedConfig[]>([]);
  const [rssStatuses, setRssStatuses] = useState<RssFeedStatus[]>([]);
  const [previewItems, setPreviewItems] = useState<{ name: string; items: RssItem[] } | null>(null);
  const [schedules, setSchedules] = useState<ScheduleRuleConfig[]>([]);
  const [webhooks, setWebhooks] = useState<WebhookConfig[]>([]);
  const [watched, setWatched] = useState<WatchedFolderConfig[]>([]);
  const [sorters, setSorters] = useState<SorterConfig[]>([]);
  const [sortSample, setSortSample] = useState('Dune.Part.Two.2024.2160p.BluRay.HDR10.x265-GROUP');
  const [sortSampleCat, setSortSampleCat] = useState('movies');
  const [sortPreview, setSortPreview] = useState<SorterPreviewResult | null>(null);

  useEffect(() => {
    api.getRss().then((r) => {
      setFeeds(r.feeds);
      setRssStatuses(r.statuses);
    });
    api.getSchedules().then(setSchedules);
    api.getWebhooks().then(setWebhooks);
    api.getWatched().then(setWatched);
    api.getSorters().then(setSorters);
  }, []);

  const statusByFeed = new Map(rssStatuses.map((s) => [s.feed_id, s]));

  return (
    <div className="space-y-4">
      <div>
        <h1 className="text-xl font-bold tracking-tight">Automation Hub</h1>
        <p className="text-xs" style={{ color: 'var(--velo-muted)' }}>
          RSS/Newznab feed watchers, weekly bandwidth scheduler, signed webhooks, and watched folders
        </p>
      </div>

      <div className="flex flex-wrap gap-2">
        {([
          ['rss', 'RSS Feeds', Rss],
          ['schedule', 'Bandwidth Scheduler', Clock],
          ['webhooks', 'Webhooks', Bell],
          ['watched', 'Watched Folders', FolderSearch],
          ['sorters', 'Media Sorters', Sparkles],
        ] as const).map(([id, label, Icon]) => (
          <button
            key={id}
            onClick={() => setTab(id)}
            className={`velo-btn ${tab === id ? 'velo-btn-primary' : ''}`}
          >
            <Icon className="h-4 w-4" /> {label}
          </button>
        ))}
      </div>

      {/* RSS TAB */}
      {tab === 'rss' && (
        <div className="space-y-3">
          <div className="flex justify-end gap-2">
            <button
              onClick={() =>
                setFeeds([
                  ...feeds,
                  {
                    id: crypto.randomUUID(),
                    name: 'New Newznab Feed',
                    url: '',
                    enabled: true,
                    interval_mins: 15,
                    category: 'default',
                    priority: 0,
                    pp_option: 3,
                    script: null,
                    include_regex: [],
                    exclude_regex: [],
                    min_size_mb: null,
                    max_size_mb: null,
                    max_age_days: null,
                    paused: false,
                  },
                ])
              }
              className="velo-btn"
            >
              <Plus className="h-4 w-4" /> Add Feed
            </button>
            <button
              onClick={async () => {
                const saved = await api.saveRss(feeds);
                setFeeds(saved);
                onToast('success', 'RSS feeds saved');
              }}
              className="velo-btn velo-btn-primary"
            >
              <Save className="h-4 w-4" /> Save Feeds
            </button>
          </div>

          {feeds.length === 0 ? (
            <div className="velo-card py-14 text-center text-sm" style={{ color: 'var(--velo-muted)' }}>
              No RSS feeds configured. Add a Newznab or Atom feed to auto-queue matching NZBs.
            </div>
          ) : (
            feeds.map((f, idx) => {
              const st = statusByFeed.get(f.id);
              const patch = (p: Partial<RssFeedConfig>) => {
                const n = [...feeds];
                n[idx] = { ...f, ...p };
                setFeeds(n);
              };
              return (
                <div key={f.id} className="velo-card p-4 space-y-3 text-xs">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <div className="flex items-center gap-2 flex-1 min-w-52">
                      <input
                        type="checkbox"
                        checked={f.enabled}
                        onChange={(e) => patch({ enabled: e.target.checked })}
                      />
                      <input
                        className="velo-input font-semibold w-52"
                        value={f.name}
                        onChange={(e) => patch({ name: e.target.value })}
                      />
                      {st && (
                        <span style={{ color: st.last_error ? '#f87171' : 'var(--velo-muted)' }}>
                          {st.last_error
                            ? `Err: ${st.last_error}`
                            : `Checked ${formatRelativeTime(st.last_checked)} · ${st.items_found} items · ${st.items_matched_session} queued`}
                        </span>
                      )}
                    </div>
                    <div className="flex items-center gap-1.5">
                      <button
                        onClick={async () => {
                          try {
                            const res = await api.previewRss(f);
                            setPreviewItems({ name: f.name, items: res.items });
                          } catch (e) {
                            onToast('error', e instanceof Error ? e.message : 'Preview failed');
                          }
                        }}
                        className="velo-btn !py-1 !px-2 !text-xs"
                      >
                        <Eye className="h-3.5 w-3.5" /> Preview
                      </button>
                      <button
                        onClick={async () => {
                          try {
                            await api.saveRss(feeds);
                            const r = await api.pollRss(f.id);
                            onToast('success', `Polled "${f.name}": ${r.items_found} found, ${r.enqueued} queued`);
                            const fresh = await api.getRss();
                            setRssStatuses(fresh.statuses);
                          } catch (e) {
                            onToast('error', e instanceof Error ? e.message : 'Poll failed');
                          }
                        }}
                        className="velo-btn !py-1 !px-2 !text-xs"
                      >
                        <RefreshCw className="h-3.5 w-3.5" /> Poll Now
                      </button>
                      <button
                        onClick={() => setFeeds(feeds.filter((_, i) => i !== idx))}
                        className="velo-btn velo-btn-danger !p-1.5"
                      >
                        <Trash2 className="h-3.5 w-3.5" />
                      </button>
                    </div>
                  </div>
                  <div className="grid grid-cols-1 md:grid-cols-4 gap-2.5">
                    <label className="md:col-span-2 flex flex-col gap-1">
                      <span style={{ color: 'var(--velo-muted)' }}>Feed URL</span>
                      <input
                        placeholder="https://indexer.example/rss?t=2000&apikey=..."
                        className="velo-input font-mono"
                        value={f.url}
                        onChange={(e) => patch({ url: e.target.value })}
                      />
                    </label>
                    <label className="flex flex-col gap-1">
                      <span style={{ color: 'var(--velo-muted)' }}>Category</span>
                      <select
                        className="velo-input"
                        value={f.category}
                        onChange={(e) => patch({ category: e.target.value })}
                      >
                        {categories.map((c) => (
                          <option key={c.name} value={c.name}>
                            {c.name}
                          </option>
                        ))}
                      </select>
                    </label>
                    <label className="flex flex-col gap-1">
                      <span style={{ color: 'var(--velo-muted)' }}>Poll Interval (mins)</span>
                      <input
                        type="number"
                        min={1}
                        className="velo-input"
                        value={f.interval_mins}
                        onChange={(e) => patch({ interval_mins: Number(e.target.value) })}
                      />
                    </label>
                    <label className="md:col-span-2 flex flex-col gap-1">
                      <span style={{ color: 'var(--velo-muted)' }}>Include Regex (one per line / comma)</span>
                      <input
                        placeholder="(?i)1080p, (?i)2160p"
                        className="velo-input font-mono"
                        value={f.include_regex.join(', ')}
                        onChange={(e) =>
                          patch({
                            include_regex: e.target.value
                              .split(',')
                              .map((s) => s.trim())
                              .filter(Boolean),
                          })
                        }
                      />
                    </label>
                    <label className="md:col-span-2 flex flex-col gap-1">
                      <span style={{ color: 'var(--velo-muted)' }}>Exclude Regex (comma-separated)</span>
                      <input
                        placeholder="(?i)CAM|TS|HDCAM"
                        className="velo-input font-mono"
                        value={f.exclude_regex.join(', ')}
                        onChange={(e) =>
                          patch({
                            exclude_regex: e.target.value
                              .split(',')
                              .map((s) => s.trim())
                              .filter(Boolean),
                          })
                        }
                      />
                    </label>
                  </div>
                </div>
              );
            })
          )}
        </div>
      )}

      {/* SCHEDULER TAB */}
      {tab === 'schedule' && (
        <div className="space-y-4">
          <div className="flex justify-end gap-2">
            <button
              onClick={() =>
                setSchedules([
                  ...schedules,
                  {
                    id: crypto.randomUUID(),
                    name: 'Night Full Speed',
                    enabled: true,
                    days: [0, 1, 2, 3, 4, 5, 6],
                    time_hhmm: '00:00',
                    action: 'set_speed_limit_kbps',
                    value: '0',
                  },
                ])
              }
              className="velo-btn"
            >
              <Plus className="h-4 w-4" /> Add Schedule
            </button>
            <button
              onClick={async () => {
                const saved = await api.saveSchedules(schedules);
                setSchedules(saved);
                onToast('success', 'Schedules saved');
              }}
              className="velo-btn velo-btn-primary"
            >
              <Save className="h-4 w-4" /> Save Schedules
            </button>
          </div>

          {/* 7x24 Visual Weekly Matrix */}
          <div className="velo-card p-4 space-y-2 overflow-x-auto">
            <div className="text-xs font-semibold">Weekly Trigger Timeline (24h local time)</div>
            <div className="min-w-[600px] space-y-1">
              <div className="grid grid-cols-[44px_repeat(24,1fr)] gap-0.5 text-[9px] text-center opacity-50">
                <div />
                {Array.from({ length: 24 }, (_, h) => (
                  <div key={h}>{h}</div>
                ))}
              </div>
              {DAYS.map((day, dIdx) => (
                <div key={day} className="grid grid-cols-[44px_repeat(24,1fr)] gap-0.5 items-center">
                  <span className="text-[11px] opacity-75">{day}</span>
                  {Array.from({ length: 24 }, (_, h) => {
                    const hit = schedules.find(
                      (s) =>
                        s.enabled &&
                        s.days.includes(dIdx) &&
                        parseInt(s.time_hhmm.split(':')[0] || '-1', 10) === h,
                    );
                    return (
                      <div
                        key={h}
                        title={hit ? `${hit.name} (${hit.time_hhmm}: ${hit.action} ${hit.value})` : `${day} ${h}:00`}
                        className="h-4 rounded-[3px]"
                        style={{
                          backgroundColor: hit ? 'var(--velo-accent)' : 'var(--velo-bg)',
                          opacity: hit ? 0.9 : 0.7,
                        }}
                      />
                    );
                  })}
                </div>
              ))}
            </div>
          </div>

          {schedules.map((s, idx) => {
            const patch = (p: Partial<ScheduleRuleConfig>) => {
              const n = [...schedules];
              n[idx] = { ...s, ...p };
              setSchedules(n);
            };
            return (
              <div key={s.id} className="velo-card p-4 space-y-3 text-xs">
                <div className="flex flex-wrap items-center gap-2 justify-between">
                  <div className="flex items-center gap-2">
                    <input
                      type="checkbox"
                      checked={s.enabled}
                      onChange={(e) => patch({ enabled: e.target.checked })}
                    />
                    <input
                      className="velo-input font-semibold w-48"
                      value={s.name}
                      onChange={(e) => patch({ name: e.target.value })}
                    />
                    <input
                      type="time"
                      className="velo-input"
                      value={s.time_hhmm}
                      onChange={(e) => patch({ time_hhmm: e.target.value })}
                    />
                    <select
                      className="velo-input"
                      value={s.action}
                      onChange={(e) => patch({ action: e.target.value as ScheduleAction })}
                    >
                      <option value="set_speed_limit_kbps">Set speed limit (KB/s, 0=∞)</option>
                      <option value="set_speed_percent">Set speed (%)</option>
                      <option value="pause_queue">Pause queue</option>
                      <option value="resume_queue">Resume queue</option>
                      <option value="pause_post_proc">Pause post-processing</option>
                      <option value="resume_post_proc">Resume post-processing</option>
                      <option value="enable_server">Enable server</option>
                      <option value="disable_server">Disable server</option>
                    </select>
                    {(s.action.startsWith('set_') || s.action.endsWith('_server')) && (
                      <input
                        placeholder={s.action.endsWith('_server') ? 'Server name/id' : 'Value'}
                        className="velo-input w-28"
                        value={s.value}
                        onChange={(e) => patch({ value: e.target.value })}
                      />
                    )}
                  </div>
                  <button
                    onClick={() => setSchedules(schedules.filter((_, i) => i !== idx))}
                    className="velo-btn velo-btn-danger !p-1.5"
                  >
                    <Trash2 className="h-3.5 w-3.5" />
                  </button>
                </div>
                <div className="flex flex-wrap gap-1.5">
                  {DAYS.map((day, dIdx) => {
                    const active = s.days.includes(dIdx);
                    return (
                      <button
                        key={day}
                        type="button"
                        onClick={() =>
                          patch({
                            days: active
                              ? s.days.filter((d) => d !== dIdx)
                              : [...s.days, dIdx].sort(),
                          })
                        }
                        className="velo-btn !py-0.5 !px-2 !text-[11px]"
                        style={
                          active
                            ? { borderColor: 'var(--velo-accent)', color: 'var(--velo-accent)' }
                            : { opacity: 0.45 }
                        }
                      >
                        {day}
                      </button>
                    );
                  })}
                </div>
              </div>
            );
          })}
        </div>
      )}

      {/* WEBHOOKS TAB */}
      {tab === 'webhooks' && (
        <div className="space-y-3">
          <div className="flex justify-end gap-2">
            <button
              onClick={() =>
                setWebhooks([
                  ...webhooks,
                  {
                    id: crypto.randomUUID(),
                    name: 'Discord Alerts',
                    enabled: true,
                    url: '',
                    provider: 'discord',
                    events: ['job_completed', 'job_failed', 'disk_low', 'server_down'],
                    headers: {},
                    secret: null,
                    gotify_token: null,
                    pushover_user: null,
                  },
                ])
              }
              className="velo-btn"
            >
              <Plus className="h-4 w-4" /> Add Webhook
            </button>
            <button
              onClick={async () => {
                const saved = await api.saveWebhooks(webhooks);
                setWebhooks(saved);
                onToast('success', 'Webhooks saved');
              }}
              className="velo-btn velo-btn-primary"
            >
              <Save className="h-4 w-4" /> Save Webhooks
            </button>
          </div>

          {webhooks.length === 0 ? (
            <div className="velo-card py-14 text-center text-sm" style={{ color: 'var(--velo-muted)' }}>
              No webhooks configured. Supports Discord embeds, Slack blocks, Gotify, Pushover, and HMAC-signed generic JSON.
            </div>
          ) : (
            webhooks.map((h, idx) => {
              const patch = (p: Partial<WebhookConfig>) => {
                const n = [...webhooks];
                n[idx] = { ...h, ...p };
                setWebhooks(n);
              };
              return (
                <div key={h.id} className="velo-card p-4 space-y-3 text-xs">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <div className="flex items-center gap-2">
                      <input
                        type="checkbox"
                        checked={h.enabled}
                        onChange={(e) => patch({ enabled: e.target.checked })}
                      />
                      <input
                        className="velo-input font-semibold w-44"
                        value={h.name}
                        onChange={(e) => patch({ name: e.target.value })}
                      />
                      <select
                        className="velo-input"
                        value={h.provider}
                        onChange={(e) => patch({ provider: e.target.value as WebhookProvider })}
                      >
                        <option value="discord">Discord</option>
                        <option value="slack">Slack</option>
                        <option value="gotify">Gotify</option>
                        <option value="pushover">Pushover</option>
                        <option value="generic">Generic JSON</option>
                      </select>
                    </div>
                    <div className="flex items-center gap-1.5">
                      <button
                        onClick={async () => {
                          try {
                            await api.saveWebhooks(webhooks);
                            await api.testWebhook(h.id);
                            onToast('success', `Test sent to "${h.name}"`);
                          } catch (e) {
                            onToast('error', e instanceof Error ? e.message : 'Test failed');
                          }
                        }}
                        className="velo-btn !py-1 !px-2 !text-xs"
                      >
                        <Send className="h-3.5 w-3.5" /> Test
                      </button>
                      <button
                        onClick={() => setWebhooks(webhooks.filter((_, i) => i !== idx))}
                        className="velo-btn velo-btn-danger !p-1.5"
                      >
                        <Trash2 className="h-3.5 w-3.5" />
                      </button>
                    </div>
                  </div>
                  <div className="grid grid-cols-1 md:grid-cols-2 gap-2.5">
                    <label className="flex flex-col gap-1">
                      <span style={{ color: 'var(--velo-muted)' }}>Endpoint URL</span>
                      <input
                        placeholder="https://discord.com/api/webhooks/..."
                        className="velo-input font-mono"
                        value={h.url}
                        onChange={(e) => patch({ url: e.target.value })}
                      />
                    </label>
                    <label className="flex flex-col gap-1">
                      <span style={{ color: 'var(--velo-muted)' }}>
                        {h.provider === 'gotify'
                          ? 'Gotify App Token'
                          : h.provider === 'pushover'
                            ? 'Pushover User Key'
                            : 'HMAC-SHA256 Signing Secret (optional)'}
                      </span>
                      <input
                        type="password"
                        className="velo-input font-mono"
                        value={
                          h.provider === 'gotify'
                            ? h.gotify_token || ''
                            : h.provider === 'pushover'
                              ? h.pushover_user || ''
                              : h.secret || ''
                        }
                        onChange={(e) => {
                          if (h.provider === 'gotify') patch({ gotify_token: e.target.value || null });
                          else if (h.provider === 'pushover') patch({ pushover_user: e.target.value || null });
                          else patch({ secret: e.target.value || null });
                        }}
                      />
                    </label>
                  </div>
                  <div className="flex flex-wrap gap-1.5">
                    {WEBHOOK_EVENTS.map((ev) => {
                      const on = h.events.includes(ev);
                      return (
                        <button
                          key={ev}
                          type="button"
                          onClick={() =>
                            patch({
                              events: on ? h.events.filter((x) => x !== ev) : [...h.events, ev],
                            })
                          }
                          className="velo-btn !py-0.5 !px-2 !text-[11px]"
                          style={
                            on
                              ? { borderColor: 'var(--velo-accent)', color: 'var(--velo-accent)' }
                              : { opacity: 0.45 }
                          }
                        >
                          {ev.replace(/_/g, ' ')}
                        </button>
                      );
                    })}
                  </div>
                </div>
              );
            })
          )}
        </div>
      )}

      {/* WATCHED FOLDERS TAB */}
      {tab === 'watched' && (
        <div className="space-y-3">
          <div className="flex justify-end gap-2">
            <button
              onClick={() =>
                setWatched([
                  ...watched,
                  {
                    id: crypto.randomUUID(),
                    name: 'Blackhole',
                    path: '/watched',
                    enabled: true,
                    category: 'default',
                    subfolder_as_category: true,
                    delete_after_import: true,
                    scan_interval_secs: 10,
                  },
                ])
              }
              className="velo-btn"
            >
              <Plus className="h-4 w-4" /> Add Folder
            </button>
            <button
              onClick={async () => {
                const saved = await api.saveWatched(watched);
                setWatched(saved);
                onToast('success', 'Watched folders saved');
              }}
              className="velo-btn velo-btn-primary"
            >
              <Save className="h-4 w-4" /> Save Folders
            </button>
          </div>
          {watched.length === 0 ? (
            <div className="velo-card py-14 text-center text-sm" style={{ color: 'var(--velo-muted)' }}>
              No watched folders configured. Drop `.nzb` or `.nzb.gz` files into a watched folder to auto-enqueue them.
            </div>
          ) : (
            watched.map((w, idx) => {
              const patch = (p: Partial<WatchedFolderConfig>) => {
                const n = [...watched];
                n[idx] = { ...w, ...p };
                setWatched(n);
              };
              return (
                <div key={w.id} className="velo-card p-4 flex flex-wrap items-center gap-3 text-xs justify-between">
                  <div className="flex flex-wrap items-center gap-2.5 flex-1">
                    <input
                      type="checkbox"
                      checked={w.enabled}
                      onChange={(e) => patch({ enabled: e.target.checked })}
                    />
                    <input
                      className="velo-input font-semibold w-36"
                      value={w.name}
                      onChange={(e) => patch({ name: e.target.value })}
                    />
                    <input
                      className="velo-input font-mono flex-1 min-w-52"
                      value={w.path}
                      onChange={(e) => patch({ path: e.target.value })}
                    />
                    <select
                      className="velo-input"
                      value={w.category}
                      onChange={(e) => patch({ category: e.target.value })}
                    >
                      {categories.map((c) => (
                        <option key={c.name} value={c.name}>
                          {c.name}
                        </option>
                      ))}
                    </select>
                    <label className="flex items-center gap-1 cursor-pointer">
                      <input
                        type="checkbox"
                        checked={w.subfolder_as_category}
                        onChange={(e) => patch({ subfolder_as_category: e.target.checked })}
                      />
                      Subfolder = Category
                    </label>
                    <label className="flex items-center gap-1 cursor-pointer">
                      <input
                        type="checkbox"
                        checked={w.delete_after_import}
                        onChange={(e) => patch({ delete_after_import: e.target.checked })}
                      />
                      Delete after import
                    </label>
                  </div>
                  <button
                    onClick={() => setWatched(watched.filter((_, i) => i !== idx))}
                    className="velo-btn velo-btn-danger !p-1.5"
                  >
                    <Trash2 className="h-3.5 w-3.5" />
                  </button>
                </div>
              );
            })
          )}
        </div>
      )}

      {/* MEDIA SORTERS TAB */}
      {tab === 'sorters' && (
        <div className="space-y-4 text-xs">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <p style={{ color: 'var(--velo-muted)' }}>
              Optional Plex / Jellyfin naming templates for standalone use (leave disabled on categories managed by Sonarr/Radarr).
            </p>
            <div className="flex gap-2">
              <button
                onClick={() =>
                  setSorters([
                    ...sorters,
                    {
                      id: crypto.randomUUID(),
                      name: 'Custom Sorter',
                      enabled: true,
                      order: sorters.length,
                      kind: 'movie',
                      categories: ['movies'],
                      template: '{title} ({year})/{title} ({year}) [{quality}].{ext}',
                      min_size_mb: 50,
                      replace_spaces: '',
                      include_subtitles: true,
                      lower_case: false,
                    },
                  ])
                }
                className="velo-btn"
              >
                <Plus className="h-4 w-4" /> Add Sorter
              </button>
              <button
                onClick={async () => {
                  const saved = await api.saveSorters(sorters);
                  setSorters(saved);
                  onToast('success', 'Media sorters saved');
                }}
                className="velo-btn velo-btn-primary"
              >
                <Save className="h-4 w-4" /> Save Sorters
              </button>
            </div>
          </div>

          {/* Live dry-run preview */}
          <div className="velo-card p-4 space-y-2.5">
            <div className="font-semibold flex items-center gap-1.5">
              <Sparkles className="h-3.5 w-3.5" style={{ color: 'var(--velo-accent)' }} />
              Live Sorter Template Preview
            </div>
            <div className="flex flex-wrap gap-2">
              <input
                className="velo-input font-mono flex-1 min-w-64"
                value={sortSample}
                onChange={(e) => setSortSample(e.target.value)}
                placeholder="Release name e.g. Severance.S02E04.1080p.WEB-DL-NTb"
              />
              <select
                className="velo-input"
                value={sortSampleCat}
                onChange={(e) => setSortSampleCat(e.target.value)}
              >
                {categories.map((c) => (
                  <option key={c.name} value={c.name}>
                    {c.name}
                  </option>
                ))}
              </select>
              <button
                onClick={async () => {
                  await api.saveSorters(sorters);
                  const res = await api.previewSorter({
                    release_name: sortSample,
                    category: sortSampleCat,
                    ext: 'mkv',
                  });
                  setSortPreview(res);
                }}
                className="velo-btn velo-btn-primary"
              >
                Test Enabled Sorters
              </button>
            </div>
            <div className="flex flex-wrap gap-1.5 text-[10px] opacity-75">
              <span>Tokens:</span>
              {[
                '{title}',
                '{year}',
                '{month:02}',
                '{day:02}',
                '{season:02}',
                '{episode:02}',
                '{quality}',
                '{resolution}',
                '{source}',
                '{codec}',
                '{hdr}',
                '{group}',
                '{category}',
                '{ext}',
              ].map((tok) => (
                <code key={tok} className="velo-elevated px-1.5 py-0.5">
                  {tok}
                </code>
              ))}
            </div>
            {sortPreview && (
              <div className="velo-elevated p-2.5 font-mono text-[11px] space-y-1">
                <div>
                  Detected: <strong>{sortPreview.parsed.detected_kind}</strong> · title=
                  <code>{sortPreview.parsed.title}</code>
                  {sortPreview.parsed.year ? ` · year=${sortPreview.parsed.year}` : ''}
                  {sortPreview.parsed.season !== null
                    ? ` · S${String(sortPreview.parsed.season).padStart(2, '0')}E${String(sortPreview.parsed.episode ?? 0).padStart(2, '0')}`
                    : ''}
                  {sortPreview.parsed.quality ? ` · ${sortPreview.parsed.quality}` : ''}
                </div>
                {sortPreview.rendered_relative_path ? (
                  <div style={{ color: 'var(--velo-accent)' }}>
                    [{sortPreview.matched_sorter}] → {sortPreview.rendered_relative_path}
                  </div>
                ) : (
                  <div style={{ color: 'var(--velo-muted)' }}>
                    No enabled sorter matched this release & category (enable a preset below and re-test).
                  </div>
                )}
              </div>
            )}
          </div>

          {sorters.map((s, idx) => {
            const patch = (p: Partial<SorterConfig>) => {
              const next = [...sorters];
              next[idx] = { ...s, ...p };
              setSorters(next);
            };
            return (
              <div key={s.id} className={`velo-card p-4 space-y-3 ${!s.enabled ? 'opacity-65' : ''}`}>
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div className="flex items-center gap-2 flex-wrap">
                    <input
                      type="checkbox"
                      checked={s.enabled}
                      onChange={(e) => patch({ enabled: e.target.checked })}
                    />
                    <input
                      className="velo-input font-semibold w-52"
                      value={s.name}
                      onChange={(e) => patch({ name: e.target.value })}
                    />
                    <select
                      className="velo-input"
                      value={s.kind}
                      onChange={(e) => patch({ kind: e.target.value as SorterKind })}
                    >
                      <option value="movie">Movie</option>
                      <option value="tv">TV Episode (SxxExx)</option>
                      <option value="date">Dated / Daily Show</option>
                      <option value="generic">Generic / Any</option>
                    </select>
                  </div>
                  <div className="flex items-center gap-1.5">
                    <button
                      onClick={async () => {
                        const res = await api.previewSorter({
                          release_name: sortSample,
                          category: sortSampleCat,
                          ext: 'mkv',
                          sorter: { ...s, enabled: true },
                        });
                        setSortPreview(res);
                      }}
                      className="velo-btn !py-1 !px-2 !text-xs"
                    >
                      <Eye className="h-3.5 w-3.5" /> Preview
                    </button>
                    <button
                      onClick={() => setSorters(sorters.filter((_, i) => i !== idx))}
                      className="velo-btn velo-btn-danger !p-1.5"
                    >
                      <Trash2 className="h-3.5 w-3.5" />
                    </button>
                  </div>
                </div>
                <div className="grid grid-cols-1 md:grid-cols-12 gap-2.5">
                  <label className="md:col-span-6 flex flex-col gap-1">
                    <span style={{ color: 'var(--velo-muted)' }}>Output Path Template</span>
                    <input
                      className="velo-input font-mono"
                      value={s.template}
                      onChange={(e) => patch({ template: e.target.value })}
                    />
                  </label>
                  <label className="md:col-span-2 flex flex-col gap-1">
                    <span style={{ color: 'var(--velo-muted)' }}>Categories (csv)</span>
                    <input
                      placeholder="* for all"
                      className="velo-input"
                      value={s.categories.join(', ')}
                      onChange={(e) =>
                        patch({
                          categories: e.target.value
                            .split(',')
                            .map((x) => x.trim())
                            .filter(Boolean),
                        })
                      }
                    />
                  </label>
                  <label className="md:col-span-2 flex flex-col gap-1">
                    <span style={{ color: 'var(--velo-muted)' }}>Min Size (MiB)</span>
                    <input
                      type="number"
                      min={0}
                      className="velo-input"
                      value={s.min_size_mb}
                      onChange={(e) => patch({ min_size_mb: Number(e.target.value) })}
                    />
                  </label>
                  <label className="md:col-span-2 flex flex-col gap-1">
                    <span style={{ color: 'var(--velo-muted)' }}>Replace Spaces</span>
                    <input
                      placeholder="(keep)"
                      className="velo-input font-mono"
                      value={s.replace_spaces}
                      onChange={(e) => patch({ replace_spaces: e.target.value })}
                    />
                  </label>
                </div>
                <div className="flex gap-5">
                  <label className="flex items-center gap-1.5 cursor-pointer">
                    <input
                      type="checkbox"
                      checked={s.include_subtitles}
                      onChange={(e) => patch({ include_subtitles: e.target.checked })}
                    />
                    Rename matching subtitle sidecars (.srt/.ass/.sub)
                  </label>
                  <label className="flex items-center gap-1.5 cursor-pointer">
                    <input
                      type="checkbox"
                      checked={s.lower_case}
                      onChange={(e) => patch({ lower_case: e.target.checked })}
                    />
                    Lowercase output path
                  </label>
                </div>
              </div>
            );
          })}
        </div>
      )}

      {/* RSS Preview Modal */}
      {previewItems && (
        <div
          className="fixed inset-0 z-50 flex items-center justify-center p-4"
          style={{ backgroundColor: 'rgba(2,6,15,0.72)', backdropFilter: 'blur(5px)' }}
          onClick={() => setPreviewItems(null)}
        >
          <div
            onClick={(e) => e.stopPropagation()}
            className="velo-card w-full max-w-3xl max-h-[82vh] flex flex-col overflow-hidden"
          >
            <div className="flex items-center justify-between px-4 py-3 border-b" style={{ borderColor: 'var(--velo-border)' }}>
              <h3 className="font-semibold text-sm">
                RSS Preview: {previewItems.name} ({previewItems.items.length} items)
              </h3>
              <button onClick={() => setPreviewItems(null)} className="velo-btn !p-1">
                <X className="h-4 w-4" />
              </button>
            </div>
            <div className="flex-1 overflow-y-auto divide-y text-xs p-2" style={{ borderColor: 'var(--velo-border)' }}>
              {previewItems.items.map((it) => (
                <div key={it.guid} className="py-2 px-2 flex items-center justify-between gap-3">
                  <div className="min-w-0">
                    <div className="font-medium truncate">{it.title}</div>
                    <div className="text-[11px] opacity-65">
                      {it.size_bytes ? formatBytes(it.size_bytes) : 'Unknown size'} · {it.match_reason}
                      {it.already_seen ? ' · (seen)' : ''}
                    </div>
                  </div>
                  <span
                    className="velo-badge shrink-0"
                    style={{
                      backgroundColor: it.matched ? 'rgba(16,185,129,0.18)' : 'var(--velo-elevated)',
                      color: it.matched ? '#34d399' : 'var(--velo-muted)',
                    }}
                  >
                    {it.matched ? 'MATCH' : 'SKIP'}
                  </span>
                </div>
              ))}
            </div>
          </div>
        </div>
      )}
    </div>
  );
};
