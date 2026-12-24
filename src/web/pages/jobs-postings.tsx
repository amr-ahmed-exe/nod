import { useEffect, useId, useState } from 'react';
import type {
  JobPosting,
  JobPostingStatus,
  JobPostingsView,
  JobSourceKind,
  JobSourcesView,
  JobSwitch,
} from '../../shared/job-postings';
import { Tabs } from '../components/tabs';
import { Button, Field, Input, Loading, Notice } from '../components/ui';
import { Switch } from '../components/check-controls';
import { usePageData } from '../hooks/use-page-data';
import { api, errorMessage, post } from '../lib/api';
import { refusal } from '../lib/refusal';
import { formatDateTime, useDateFormat } from '../lib/date-format';
import { pageDataCache } from '../lib/page-data-cache';
import { DeleteButton, JobSearch, useKept } from './jobs-list';
import { JobMail, refreshJobMail } from './jobs-mail';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

type StatusFilter = JobPostingStatus | 'all';

const sourcesPath = '/api/jobs/sources';
let postingsPath = '';

export function refreshPostings() {
  void pageDataCache.refresh(sourcesPath, true);
  if (postingsPath) void pageDataCache.refresh(postingsPath, true);
  refreshJobMail();
}

const statusLabels: Record<StatusFilter, string> = {
  get new() {
    return uiText('common.new');
  },
  get shortlisted() {
    return uiText('jobs.shortlisted');
  },
  get skipped() {
    return uiText('jobs.skipped');
  },
  get applied() {
    return uiText('jobs.applied');
  },
  get all() {
    return uiText('common.all');
  },
};
const sourceLabels: Record<JobSourceKind, string> = {
  get 'career-ops'() {
    return uiText('jobs.scans');
  },
  telegram: 'Telegram',
  get email() {
    return uiText('jobs.alert_emails');
  },
  get web() {
    return uiText('jobs.web');
  },
};
const switchLabels: Record<JobSwitch, { label: string; hint: string }> = {
  scan: {
    get label() {
      return uiText('jobs.career_sites');
    },
    get hint() {
      return uiText('jobs.career_sites_hint');
    },
  },
  'scan:full': {
    get label() {
      return uiText('jobs.weekly_sweep');
    },
    get hint() {
      return uiText('jobs.weekly_sweep_hint');
    },
  },
  email: {
    get label() {
      return uiText('jobs.job_alerts');
    },
    get hint() {
      return uiText('jobs.job_alerts_hint');
    },
  },
};

const send = <T,>(path: string, method: string, body?: unknown) =>
  api<T>(path, { method, ...(body === undefined ? {} : { body: JSON.stringify(body) }) });

const safeLink = (url: string) => /^https?:\/\//i.test(url);

function sourceText(source: JobPosting['sources'][number]) {
  if (source.kind === 'telegram') return `Telegram @${source.detail}`;
  return source.detail
    ? `${sourceLabels[source.kind]} · ${source.detail}`
    : sourceLabels[source.kind];
}

export function PostingCard({ posting, onChanged }: { posting: JobPosting; onChanged(): void }) {
  useInterfaceLanguage();
  const format = useDateFormat();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const change = async (method: 'PATCH' | 'DELETE', body?: unknown) => {
    setBusy(true);
    setError('');
    try {
      await send(`/api/jobs/postings/${posting.id}`, method, body);
      onChanged();
    } catch (cause) {
      setError(refusal(cause));
      onChanged();
    } finally {
      setBusy(false);
    }
  };
  const move = (status: JobPostingStatus) =>
    change('PATCH', { status, revision: posting.revision });
  const place = [posting.company, posting.location].filter(Boolean).join(' · ');
  const programme = [posting.programme, posting.track].filter(Boolean).join(' · ');
  const note = posting.summary || posting.excerpt;
  const applied = posting.status === 'applied';
  const chat = posting.applyChatId;
  return (
    <article className="saved-plan jobs-posting">
      <div className="saved-plan-title">
        <h2 dir="auto">
          {safeLink(posting.url) ? (
            <a href={posting.url} target="_blank" rel="noopener noreferrer">
              {posting.title}
            </a>
          ) : (
            posting.title
          )}
        </h2>
        {posting.score !== null && (
          <span
            className={`jobs-badge${posting.scoreKind === 'full' ? ' jobs-badge-main' : ''}`}
            title={
              posting.scoreKind === 'full' ? uiText('jobs.full_read') : uiText('jobs.quick_read')
            }
          >
            {posting.score.toFixed(1)}
            {posting.scoreKind === 'full' ? '' : uiText('jobs.quick_mark')}
          </span>
        )}
        {posting.closed && (
          <span className="jobs-badge jobs-badge-warning" title={uiText('jobs.closed_hint')}>
            {uiText('jobs.closed')}
          </span>
        )}
        {posting.status !== 'new' && (
          <span className="jobs-badge">{statusLabels[posting.status]}</span>
        )}
      </div>
      {place && (
        <p className="jobs-posting-place" dir="auto">
          {place}
        </p>
      )}
      {programme && (
        <p className="jobs-meta" dir="auto">
          {programme}
        </p>
      )}
      {note && (
        <p className={posting.summary ? 'jobs-posting-note' : 'jobs-posting-note muted'} dir="auto">
          {note}
        </p>
      )}
      <p className="jobs-meta">
        {posting.sources.map(sourceText).join(', ')}
        {uiText('jobs.found_on')}
        <time dateTime={posting.firstSeenAt}>{formatDateTime(posting.firstSeenAt, format)}</time>
        {posting.postedAt && (
          <>
            {uiText('jobs.posted_on')}
            <time dateTime={posting.postedAt}>{formatDateTime(posting.postedAt, format)}</time>
          </>
        )}
      </p>
      {(applied || posting.tailoredCv) && (
        <p className="jobs-meta">
          {applied &&
            (posting.appliedAt ? (
              <>
                {uiText('jobs.applied_on')}
                <time dateTime={posting.appliedAt}>
                  {formatDateTime(posting.appliedAt, format)}
                </time>
              </>
            ) : (
              uiText('jobs.applied')
            ))}
          {applied && posting.applicationRef && (
            <>
              {uiText('jobs.reference')}
              <span dir="auto">{posting.applicationRef}</span>
            </>
          )}
          {posting.tailoredCv && (
            <>
              {applied ? ' · ' : ''}
              <a href={posting.tailoredCv.url} target="_blank" rel="noreferrer">
                {applied ? uiText('jobs.tailored_cv') : uiText('jobs.tailored_cv_unsent')}
              </a>
            </>
          )}
        </p>
      )}
      <div className="jobs-actions">
        {chat && (
          <Button
            size="sm"
            variant="secondary"
            onClick={() =>
              window.dispatchEvent(new CustomEvent('nod:open-chat', { detail: { taskId: chat } }))
            }
          >
            {uiText('jobs.apply_chat')}
          </Button>
        )}
        {posting.peopleLink && (
          <Button
            size="sm"
            variant="secondary"
            render={<a href={posting.peopleLink.url} target="_blank" rel="noopener noreferrer" />}
          >
            {uiText(posting.peopleLink.page ? 'jobs.people_on_linkedin' : 'jobs.find_on_linkedin')}
          </Button>
        )}
        {posting.status !== 'shortlisted' && !applied && (
          <Button
            size="sm"
            variant="secondary"
            disabled={busy}
            onClick={() => void move('shortlisted')}
          >
            {uiText('jobs.shortlist')}
          </Button>
        )}
        {posting.status !== 'skipped' && !applied && (
          <Button size="sm" variant="ghost" disabled={busy} onClick={() => void move('skipped')}>
            {uiText('jobs.skip')}
          </Button>
        )}
        {!applied && (
          <Button size="sm" variant="ghost" disabled={busy} onClick={() => void move('applied')}>
            {uiText('jobs.i_applied')}
          </Button>
        )}
        {posting.status !== 'new' && (
          <Button size="sm" variant="ghost" disabled={busy} onClick={() => void move('new')}>
            {uiText('jobs.back_to_new')}
          </Button>
        )}
        <DeleteButton
          confirm={uiText('jobs.delete_posting')}
          disabled={busy}
          onDelete={() => void change('DELETE')}
        />
      </div>
      {error && <Notice>{error}</Notice>}
    </article>
  );
}

export function Postings() {
  useInterfaceLanguage();
  const tabsId = useId();
  const [status, setStatus] = useState<StatusFilter>('new');
  const [minScore, setMinScore] = useState('');
  const [source, setSource] = useState<JobSourceKind | ''>('');
  const [search, setSearch] = useState('');
  const [limit, setLimit] = useState(100);
  const query = new URLSearchParams({ status, limit: String(limit) });
  if (minScore) query.set('minScore', minScore);
  if (source) query.set('source', source);
  if (search) query.set('search', search);
  const path = `/api/jobs/postings?${query}`;
  useEffect(() => {
    postingsPath = path;
    return () => {
      postingsPath = '';
    };
  }, [path]);
  const data = usePageData<JobPostingsView>(path);
  const view = useKept(data.data, status);
  const counts = view?.counts;
  const total = counts ? Object.values(counts).reduce((sum, count) => sum + count, 0) : undefined;
  return (
    <div className="jobs-panel">
      <div className="jobs-filters">
        <Tabs
          id={tabsId}
          panelId={`${tabsId}-list`}
          label={uiText('jobs.posting_status')}
          size="compact"
          variant="underline"
          value={status}
          items={(['new', 'shortlisted', 'applied', 'skipped', 'all'] as const).map((value) => ({
            value,
            label: statusLabels[value],
            count: value === 'all' ? total : counts?.[value],
          }))}
          onValueChange={(value) => {
            setStatus(value);
            setLimit(100);
          }}
        />
        <JobSearch
          label={uiText('jobs.search_postings')}
          onSearch={(value) => {
            setSearch(value);
            setLimit(100);
          }}
        />
        <div className="jobs-numbers">
          <Field label={uiText('jobs.score')}>
            <select
              className="input"
              value={minScore}
              onChange={(event) => setMinScore(event.target.value)}
            >
              <option value="">{uiText('jobs.any_score')}</option>
              <option value="3">{uiText('jobs.three_up')}</option>
              <option value="4">{uiText('jobs.four_up')}</option>
            </select>
          </Field>
          <Field label={uiText('common.source')}>
            <select
              className="input"
              value={source}
              onChange={(event) => setSource(event.target.value as JobSourceKind | '')}
            >
              <option value="">{uiText('jobs.every_source')}</option>
              {(Object.keys(sourceLabels) as JobSourceKind[]).map((kind) => (
                <option key={kind} value={kind}>
                  {sourceLabels[kind]}
                </option>
              ))}
            </select>
          </Field>
        </div>
      </div>
      <div id={`${tabsId}-list`} role="tabpanel" aria-labelledby={`${tabsId}-${status}`}>
        {data.error ? (
          <Notice>
            {uiText('jobs.postings_failed')} {data.error}
          </Notice>
        ) : !view ? (
          <Loading label={uiText('jobs.postings_loading')} />
        ) : view.postings.length ? (
          <div className="saved-plan-list" aria-busy={!data.data}>
            {view.postings.map((posting) => (
              <PostingCard key={posting.id} posting={posting} onChanged={refreshPostings} />
            ))}
            {view.postings.length < view.total && (
              <Button size="sm" variant="ghost" onClick={() => setLimit(limit + 100)}>
                {uiText('jobs.show_more_of', { shown: view.postings.length, total: view.total })}
              </Button>
            )}
          </div>
        ) : (
          <p className="muted">
            {search || minScore || source
              ? uiText('jobs.no_match')
              : status === 'new'
                ? uiText('jobs.no_new_postings')
                : uiText('jobs.no_postings')}
          </p>
        )}
      </div>
    </div>
  );
}

export function Sources() {
  useInterfaceLanguage();
  const format = useDateFormat();
  const data = usePageData<JobSourcesView>(sourcesPath);
  const [name, setName] = useState('');
  const [busy, setBusy] = useState('');
  const [error, setError] = useState('');
  const [removing, setRemoving] = useState('');
  const act = async (key: string, run: () => Promise<unknown>) => {
    setBusy(key);
    setError('');
    try {
      await run();
      await pageDataCache.refresh(sourcesPath, true);
      return true;
    } catch (cause) {
      setError(errorMessage(cause));
      void pageDataCache.refresh(sourcesPath, true);
      return false;
    } finally {
      setBusy('');
    }
  };
  if (data.error)
    return (
      <Notice>
        {uiText('jobs.sources_failed')} {data.error}
      </Notice>
    );
  if (!data.data) return <Loading label={uiText('jobs.sources_loading')} />;
  const view = data.data;
  return (
    <div className="jobs-panel">
      <p className="muted">{uiText('jobs.sources_intro')}</p>
      {error && <Notice>{error}</Notice>}
      <section className="saved-plan jobs-sources" aria-labelledby="jobs-channels-title">
        <h2 id="jobs-channels-title">{uiText('jobs.telegram_channels')}</h2>
        <p className="jobs-meta">{uiText('jobs.public_only')}</p>
        {view.channels.length ? (
          <ul className="jobs-source-list" role="list">
            {view.channels.map((channel) => (
              <li key={channel.name}>
                <div className="jobs-source-name">
                  <a
                    href={`https://t.me/s/${channel.name}`}
                    target="_blank"
                    rel="noopener noreferrer"
                  >
                    <bdi dir="ltr">@{channel.name}</bdi>
                  </a>
                  <span className="jobs-meta">
                    {channel.lastError
                      ? uiText('jobs.last_read_failed', { lastError: channel.lastError })
                      : channel.lastReadAt
                        ? uiText('jobs.read_at', {
                            value1: formatDateTime(channel.lastReadAt, format),
                          })
                        : uiText('jobs.not_read')}
                  </span>
                </div>
                <div className="jobs-actions">
                  <Switch
                    checked={channel.enabled}
                    aria-label={uiText('jobs.read_channel', { name: channel.name })}
                    disabled={Boolean(busy)}
                    onCheckedChange={(enabled) =>
                      void act(channel.name, () =>
                        send(`/api/jobs/sources/telegram/${channel.name}`, 'PATCH', {
                          enabled,
                          revision: channel.revision,
                        }),
                      )
                    }
                  />
                  {removing === channel.name ? (
                    <>
                      <Button
                        size="sm"
                        variant="destructive"
                        disabled={Boolean(busy)}
                        onClick={() =>
                          void act(channel.name, () =>
                            send(`/api/jobs/sources/telegram/${channel.name}`, 'DELETE'),
                          )
                        }
                      >
                        {uiText('common.remove_4')}
                      </Button>
                      <Button size="sm" variant="ghost" onClick={() => setRemoving('')}>
                        {uiText('common.keep_2')}
                      </Button>
                    </>
                  ) : (
                    <Button size="sm" variant="ghost" onClick={() => setRemoving(channel.name)}>
                      {uiText('common.remove_4')}
                    </Button>
                  )}
                </div>
              </li>
            ))}
          </ul>
        ) : (
          <p className="muted">{uiText('jobs.no_channels')}</p>
        )}
        <form
          className="jobs-add-channel"
          onSubmit={async (event) => {
            event.preventDefault();
            if (await act('add', () => post(`${sourcesPath}/telegram`, { name }))) setName('');
          }}
        >
          <Field label={uiText('jobs.add_channel')}>
            <Input
              value={name}
              maxLength={200}
              placeholder={uiText('jobs.channel_placeholder')}
              onChange={(event) => setName(event.target.value)}
            />
          </Field>
          <Button type="submit" size="sm" disabled={!name.trim() || Boolean(busy)}>
            {busy === 'add' ? uiText('common.adding') : uiText('common.add')}
          </Button>
        </form>
      </section>
      <section className="saved-plan jobs-sources" aria-labelledby="jobs-scanners-title">
        <h2 id="jobs-scanners-title">{uiText('jobs.scanners')}</h2>
        <ul className="jobs-source-list" role="list">
          {view.switches.map((entry) => (
            <li key={entry.key}>
              <div className="jobs-source-name">
                <span>{switchLabels[entry.key].label}</span>
                <span className="jobs-meta">
                  {switchLabels[entry.key].hint}
                  {entry.key === 'scan' &&
                    (view.boards.length || view.companies
                      ? uiText('jobs.boards', {
                          value1: view.boards.join(', ') || uiText('jobs.boards_none'),
                          companies: view.companies,
                        })
                      : uiText('jobs.starts_with_roles'))}
                  {entry.key === 'scan:full' &&
                    entry.lastRunAt &&
                    uiText('jobs.last_sweep', { value1: formatDateTime(entry.lastRunAt, format) })}
                </span>
              </div>
              <Switch
                checked={entry.enabled}
                aria-label={switchLabels[entry.key].label}
                disabled={Boolean(busy)}
                onCheckedChange={(enabled) =>
                  void act(entry.key, () =>
                    send(`${sourcesPath}/switches/${encodeURIComponent(entry.key)}`, 'PUT', {
                      enabled,
                      revision: entry.revision,
                    }),
                  )
                }
              />
            </li>
          ))}
        </ul>
      </section>
      <JobMail />
    </div>
  );
}
