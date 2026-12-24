import { useEffect, useId, useRef, useState, type ReactNode } from 'react';
import type { Artifact } from '../../shared/contracts';
import {
  jobPlaceholders,
  unknownPlaceholders,
  type JobCv,
  type JobProfile,
  type JobProfileView,
  type JobRevision,
  type JobSetup,
  type JobTemplate,
  type JobTemplatesView,
} from '../../shared/jobs';
import { CircleCheck, Circle } from '../components/icons';
import { Tabs } from '../components/tabs';
import { Button, Field, Input, Loading, Notice } from '../components/ui';
import { usePageData } from '../hooks/use-page-data';
import { api, apiResponse, errorMessage, post } from '../lib/api';
import { extractCvText } from '../lib/cv-text';
import { subscribeAppEvents } from '../lib/app-events';
import { pageDataCache } from '../lib/page-data-cache';
import { formatDateTime, useDateFormat } from '../lib/date-format';
import { Companies, refreshCompanies } from './jobs-companies';
import { languageOptions, languageSelect, textDirection } from './jobs-language';
import { Automation, automationPath } from './jobs-automation';
import { Helper, helperPath } from './jobs-helper';
import { Postings, refreshPostings, Sources } from './jobs-postings';
import { UnsavedJobs, useUnsaved, useUnsavedJobs } from './jobs-unsaved';
import { keptEdits, sameValue } from '../lib/kept-edits';
import './jobs.css';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

type View =
  'postings' | 'companies' | 'cvs' | 'profile' | 'automation' | 'templates' | 'sources' | 'helper';
type Message = { kind: 'info' | 'success' | 'error'; text: string } | null;

const checklist: Record<JobSetup['items'][number]['key'], string> = {
  get cv() {
    return uiText('jobs.add_cv_hint');
  },
  get profile() {
    return uiText('jobs.profile_drafted');
  },
  get templates() {
    return uiText('jobs.templates_saved');
  },
};

const send = <T,>(path: string, method: string, body?: unknown) =>
  api<T>(path, { method, ...(body === undefined ? {} : { body: JSON.stringify(body) }) });

const jobPaths = [
  '/api/jobs/setup',
  '/api/jobs/cvs',
  '/api/jobs/profile',
  automationPath,
  '/api/jobs/templates',
  helperPath,
];
const refreshAll = () => {
  for (const path of jobPaths) void pageDataCache.refresh(path, true);
  refreshPostings();
  refreshCompanies();
};

const lines = (value: string) =>
  value
    .split('\n')
    .map((line) => line.trim())
    .filter(Boolean);

const placeholderLabels: Record<(typeof jobPlaceholders)[number], string> = {
  get greeting() {
    return uiText('jobs.greeting');
  },
  get first_name() {
    return uiText('jobs.first_name');
  },
  get company() {
    return uiText('jobs.company');
  },
  get programme() {
    return uiText('jobs.programme');
  },
  get track() {
    return uiText('jobs.track');
  },
  get role() {
    return uiText('jobs.role');
  },
  get my_name() {
    return uiText('jobs.my_name');
  },
  get my_intro() {
    return uiText('jobs.my_intro');
  },
};

const greetingFields = [
  {
    key: 'morning',
    get label() {
      return uiText('jobs.morning');
    },
  },
  {
    key: 'afternoon',
    get label() {
      return uiText('jobs.afternoon');
    },
  },
  {
    key: 'evening',
    get label() {
      return uiText('jobs.evening');
    },
  },
  {
    key: 'default',
    get label() {
      return uiText('jobs.any_time');
    },
  },
] as const;

function Checklist({ setup }: { setup: JobSetup }) {
  useInterfaceLanguage();
  if (setup.items.every((item) => item.done)) return null;
  return (
    <section className="jobs-checklist" aria-labelledby="jobs-checklist-title">
      <h2 id="jobs-checklist-title">{uiText('jobs.get_started')}</h2>
      <ul>
        {setup.items.map((item) => (
          <li key={item.key} data-done={item.done}>
            {item.done ? (
              <CircleCheck size={16} aria-label={uiText('common.done')} />
            ) : (
              <Circle size={16} aria-label={uiText('jobs.to_do')} />
            )}
            {checklist[item.key]}
          </li>
        ))}
      </ul>
    </section>
  );
}

function History<T>({
  path,
  describe,
  onRestore,
}: {
  path: string;
  describe(entry: JobRevision<T>): string;
  onRestore(entry: JobRevision<T>): Promise<void>;
}) {
  useInterfaceLanguage();
  const format = useDateFormat();
  const [entries, setEntries] = useState<JobRevision<T>[] | null>(null);
  const [error, setError] = useState('');
  const [busy, setBusy] = useState('');
  useEffect(() => {
    let active = true;
    api<JobRevision<T>[]>(path).then(
      (value) => active && setEntries(value),
      (cause) => active && setError(errorMessage(cause)),
    );
    return () => {
      active = false;
    };
  }, [path]);
  if (error)
    return (
      <Notice>
        {uiText('jobs.versions_failed')} {error}
      </Notice>
    );
  if (!entries) return <Loading label={uiText('jobs.loading_versions')} />;
  if (!entries.length) return <p className="muted">{uiText('jobs.no_versions')}</p>;
  return (
    <ol className="jobs-history" role="list">
      {entries.map((entry, index) => (
        <li key={entry.id}>
          <span>
            {uiText('jobs.version')} {entry.revision} · {entry.actor === 'owner' ? 'you' : 'Nod'} ·{' '}
            <time dateTime={entry.createdAt}>{formatDateTime(entry.createdAt, format)}</time> ·{' '}
            {describe(entry)}
          </span>
          {index > 0 && (
            <Button
              size="sm"
              variant="ghost"
              disabled={Boolean(busy)}
              onClick={async () => {
                setBusy(entry.id);
                setError('');
                try {
                  await onRestore(entry);
                } catch (cause) {
                  setError(errorMessage(cause));
                } finally {
                  setBusy('');
                }
              }}
            >
              {busy === entry.id ? uiText('jobs.restoring') : uiText('common.restore')}
            </Button>
          )}
        </li>
      ))}
    </ol>
  );
}

function CvCard({ cv }: { cv: JobCv }) {
  useInterfaceLanguage();
  const format = useDateFormat();
  const [editing, setEditing] = useState<{ base: number; label: string; markdown: string } | null>(
    null,
  );
  useUnsaved(
    `cvs:${cv.id}`,
    Boolean(editing && (editing.label !== cv.label || editing.markdown !== cv.markdown)),
  );
  const [history, setHistory] = useState(false);
  const [confirming, setConfirming] = useState<'archive' | 'delete' | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const act = async (run: () => Promise<unknown>) => {
    setBusy(true);
    setError('');
    try {
      await run();
      refreshAll();
      return true;
    } catch (cause) {
      setError(errorMessage(cause));
      return false;
    } finally {
      setBusy(false);
    }
  };
  const start = () => setEditing({ base: cv.revision, label: cv.label, markdown: cv.markdown });
  const reconvert = () =>
    act(async () => {
      if (!cv.file) throw new Error(uiText('jobs.no_file'));
      const response = await apiResponse(cv.file.url);
      if (!response.ok) throw new Error(uiText('jobs.cv_unreadable'));
      const blob = await response.blob();
      const sourceText = await extractCvText(
        new File([blob], cv.file.name, { type: cv.file.mimeType }),
      );
      await post(`/api/jobs/cvs/${cv.id}/convert`, { sourceText });
    });
  return (
    <article className="saved-plan jobs-cv">
      <div className="saved-plan-title">
        <h2>{cv.label}</h2>
        {cv.isMain && <span className="jobs-badge jobs-badge-main">{uiText('jobs.main')}</span>}
        <span className="jobs-badge">
          {cv.converting
            ? uiText('jobs.converting')
            : cv.status === 'ready'
              ? uiText('jobs.ready')
              : uiText('jobs.not_converted')}
        </span>
      </div>
      <p className="jobs-meta">
        {cv.file ? (
          <a href={cv.file.url} target="_blank" rel="noreferrer">
            {cv.file.name}
          </a>
        ) : (
          uiText('common.file_3')
        )}
        {cv.pdf && cv.pdf.id !== cv.file?.id && (
          <>
            {' · '}
            <a href={cv.pdf.url} target="_blank" rel="noreferrer">
              PDF
            </a>
          </>
        )}
        {uiText('jobs.updated')}
        <time dateTime={cv.updatedAt}>{formatDateTime(cv.updatedAt, format)}</time>
      </p>
      {editing ? (
        <form
          className="form-stack"
          onSubmit={async (event) => {
            event.preventDefault();
            let base = editing.base;
            const saved = await act(async () => {
              base = (
                await send<JobCv>(`/api/jobs/cvs/${cv.id}`, 'PATCH', {
                  label: editing.label,
                  markdown: editing.markdown,
                  revision: editing.base,
                })
              ).revision;
            });
            if (saved)
              setEditing((now) =>
                now && (now.label !== editing.label || now.markdown !== editing.markdown)
                  ? { ...now, base }
                  : null,
              );
          }}
        >
          {cv.revision !== editing.base && (
            <Notice kind="info">
              {uiText('jobs.newer_text')}{' '}
              <Button
                type="button"
                size="sm"
                variant="ghost"
                onClick={() => setEditing({ ...editing, base: cv.revision, markdown: cv.markdown })}
              >
                {uiText('jobs.load_newer')}
              </Button>
            </Notice>
          )}
          <Field label={uiText('common.name')}>
            <Input
              value={editing.label}
              maxLength={80}
              onChange={(event) => setEditing({ ...editing, label: event.target.value })}
            />
          </Field>
          <Field label={uiText('jobs.cv_text')} hint={uiText('jobs.cv_markdown')}>
            <textarea
              className="input jobs-markdown"
              dir="auto"
              value={editing.markdown}
              onChange={(event) => setEditing({ ...editing, markdown: event.target.value })}
            />
          </Field>
          <div className="jobs-actions">
            <Button type="submit" size="sm" disabled={busy || !editing.label.trim()}>
              {busy ? uiText('common.saving') : uiText('common.save_2')}
            </Button>
            <Button type="button" size="sm" variant="ghost" onClick={() => setEditing(null)}>
              {uiText('common.cancel')}
            </Button>
          </div>
        </form>
      ) : (
        <div className="jobs-actions">
          {!cv.isMain && (
            <Button
              size="sm"
              variant="secondary"
              disabled={busy}
              onClick={() => void act(() => post(`/api/jobs/cvs/${cv.id}/main`))}
            >
              {uiText('jobs.make_main')}
            </Button>
          )}
          <Button size="sm" variant="ghost" onClick={start}>
            {uiText('common.edit_5')}
          </Button>
          <Button
            size="sm"
            variant="ghost"
            aria-expanded={history}
            onClick={() => setHistory(!history)}
          >
            {uiText('jobs.history')}
          </Button>
          {cv.status === 'converting' && !cv.converting && (
            <Button size="sm" variant="ghost" disabled={busy} onClick={() => void reconvert()}>
              {uiText('jobs.convert_again')}
            </Button>
          )}
          {confirming ? (
            <>
              <Button
                size="sm"
                variant="destructive"
                disabled={busy}
                onClick={() =>
                  void act(() =>
                    confirming === 'archive'
                      ? post(`/api/jobs/cvs/${cv.id}/archive`)
                      : send(`/api/jobs/cvs/${cv.id}`, 'DELETE'),
                  )
                }
              >
                {confirming === 'archive' ? uiText('jobs.archive_cv') : uiText('jobs.delete_cv')}
              </Button>
              <Button size="sm" variant="ghost" onClick={() => setConfirming(null)}>
                {uiText('common.keep_2')}
              </Button>
            </>
          ) : (
            <>
              <Button size="sm" variant="ghost" onClick={() => setConfirming('archive')}>
                {uiText('common.archive')}
              </Button>
              <Button size="sm" variant="ghost" onClick={() => setConfirming('delete')}>
                {uiText('common.delete')}
              </Button>
            </>
          )}
        </div>
      )}
      {history && !editing && (
        <History<{ markdown: string }>
          key={cv.revision}
          path={`/api/jobs/cvs/${cv.id}/revisions`}
          describe={(entry) => uiText('jobs.characters', { count: entry.data.markdown.length })}
          onRestore={async (entry) => {
            await post(`/api/jobs/cvs/${cv.id}/revisions/${entry.id}/restore`);
            refreshAll();
          }}
        />
      )}
      {cv.conversionError && <Notice>{cv.conversionError}</Notice>}
      {error && <Notice>{error}</Notice>}
    </article>
  );
}

function Cvs() {
  useInterfaceLanguage();
  const cvs = usePageData<JobCv[]>('/api/jobs/cvs');
  const input = useRef<HTMLInputElement>(null);
  const [uploading, setUploading] = useState(false);
  const [message, setMessage] = useState<Message>(null);
  const upload = async (file: File) => {
    setUploading(true);
    setMessage(null);
    try {
      const sourceText = await extractCvText(file);
      const body = new FormData();
      body.append('file', file);
      const artifact = await api<Artifact>('/api/uploads', { method: 'POST', body });
      const result = await post<{ cv: JobCv; conversion: string }>('/api/jobs/cvs', {
        uploadId: artifact.id,
        label: file.name.replace(/\.[^.]+$/, '').slice(0, 80) || 'CV',
        sourceText,
      });
      setMessage(
        result.conversion === 'started'
          ? {
              kind: 'info',
              text: uiText('jobs.converting_now', { label: result.cv.label }),
            }
          : {
              kind: 'error',
              text: uiText('jobs.saved_not_converted', { conversion: result.conversion }),
            },
      );
      refreshAll();
    } catch (cause) {
      setMessage({ kind: 'error', text: errorMessage(cause) });
    } finally {
      setUploading(false);
      if (input.current) input.current.value = '';
    }
  };
  return (
    <div className="jobs-panel">
      <div className="jobs-toolbar">
        <p>{uiText('jobs.pdf_or_word')}</p>
        <input
          ref={input}
          type="file"
          hidden
          accept=".pdf,.docx,application/pdf,application/vnd.openxmlformats-officedocument.wordprocessingml.document"
          onChange={(event) => {
            const file = event.target.files?.[0];
            if (file) void upload(file);
          }}
        />
        <Button size="sm" disabled={uploading} onClick={() => input.current?.click()}>
          {uploading ? uiText('common.uploading') : uiText('jobs.add_cv')}
        </Button>
      </div>
      {message && <Notice kind={message.kind}>{message.text}</Notice>}
      {cvs.error && (
        <Notice>
          {uiText('jobs.cvs_failed')} {cvs.error}
        </Notice>
      )}
      {!cvs.data ? (
        !cvs.error && <Loading label={uiText('jobs.loading_cvs')} />
      ) : cvs.data.length ? (
        <div className="saved-plan-list">
          {cvs.data.map((cv) => (
            <CvCard key={cv.id} cv={cv} />
          ))}
        </div>
      ) : (
        <p className="muted">{uiText('jobs.no_cvs')}</p>
      )}
    </div>
  );
}

type ProfileForm = Record<
  | 'name'
  | 'intro'
  | 'location'
  | 'targetRoles'
  | 'regions'
  | 'languages'
  | 'languageDefault'
  | 'byCountry'
  | 'programmes'
  | 'workAuthorization'
  | 'links'
  | 'daily'
  | 'weekly'
  | 'noAcceptDays'
  | 'noReplyDays'
  | 'followUpDays'
  | 'waveSize'
  | 'waveMax',
  string
>;

function toForm(profile: JobProfile): ProfileForm {
  return {
    name: profile.name,
    intro: profile.intro,
    location: profile.location,
    targetRoles: profile.targetRoles.join('\n'),
    regions: profile.regions.join('\n'),
    languages: profile.languages.join('\n'),
    languageDefault: profile.languageRule.default,
    byCountry: Object.entries(profile.languageRule.byCountry)
      .map(([country, language]) => `${country} = ${language}`)
      .join('\n'),
    programmes: profile.programmes
      .map(({ name, company, tracks }) => {
        const programme = company ? `${name} @ ${company}` : name;
        return tracks.length ? `${programme}: ${tracks.join(', ')}` : programme;
      })
      .join('\n'),
    workAuthorization: profile.workAuthorization,
    links: profile.links.map((entry) => `${entry.label}: ${entry.url}`).join('\n'),
    daily: String(profile.inviteLimits.daily),
    weekly: String(profile.inviteLimits.weekly),
    noAcceptDays: String(profile.noLuck.noAcceptDays),
    noReplyDays: String(profile.noLuck.noReplyDays),
    followUpDays: String(profile.followUpDays),
    waveSize: String(profile.waves.size),
    waveMax: String(profile.waves.max),
  };
}

function fromForm(form: ProfileForm, applyLimits: JobProfile['applyLimits']): JobProfile {
  const split = (line: string, separator: RegExp) => {
    const match = separator.exec(line);
    return match
      ? [line.slice(0, match.index).trim(), line.slice(match.index + match[0].length).trim()]
      : [line, ''];
  };
  return {
    name: form.name.trim(),
    intro: form.intro.trim(),
    location: form.location.trim(),
    targetRoles: lines(form.targetRoles),
    regions: lines(form.regions),
    languages: lines(form.languages),
    languageRule: {
      default: form.languageDefault.trim() || 'en',
      byCountry: Object.fromEntries(
        lines(form.byCountry).map((line) => {
          const [country, language] = split(line, /\s*[=:]\s*/);
          return [country!.toUpperCase(), language!];
        }),
      ),
    },
    programmes: lines(form.programmes).map((line) => {
      const [programme, tracks] = split(line, /:\s*/);
      const [name, company] = split(programme!, /\s+@\s*/);
      return {
        name: name!,
        ...(company ? { company } : {}),
        tracks: tracks
          ? tracks
              .split(',')
              .map((track) => track.trim())
              .filter(Boolean)
          : [],
      };
    }),
    workAuthorization: form.workAuthorization.trim(),
    links: lines(form.links).map((line) => {
      const [label, url] = split(line, /:\s+/);
      return { label: label!, url: url! };
    }),
    inviteLimits: { daily: Number(form.daily), weekly: Number(form.weekly) },
    noLuck: { noAcceptDays: Number(form.noAcceptDays), noReplyDays: Number(form.noReplyDays) },
    followUpDays: Number(form.followUpDays),
    waves: { size: Number(form.waveSize), max: Number(form.waveMax) },
    applyLimits,
  };
}

function useDraft<T, D>(data: T | null, revision: (value: T) => number, draft: (value: T) => D) {
  const [state, setState] = useState<{ base: number; value: D; saved: D } | null>(null);
  const load = (value: T) => {
    const saved = draft(value);
    setState({ base: revision(value), value: saved, saved });
  };
  const unsaved = Boolean(state && !sameValue(state.value, state.saved));
  useEffect(() => {
    if (data && (!state || (!unsaved && revision(data) !== state.base))) load(data);
  }, [data, state, unsaved, revision, draft]);
  return {
    state,
    unsaved,
    stale: Boolean(data && state && revision(data) !== state.base),
    edit: (value: D) => state && setState({ ...state, value }),
    reset: () => data && load(data),
    replace: load,
    keep: (value: T, sent: D) =>
      setState((now) => {
        const saved = draft(value);
        return {
          base: revision(value),
          value: now ? keptEdits(now.value, sent, saved) : saved,
          saved,
        };
      }),
  };
}

const profileRevision = (view: JobProfileView) => view.revision;
const profileDraft = (view: JobProfileView) => toForm(view.profile);

function Profile() {
  useInterfaceLanguage();
  const data = usePageData<JobProfileView>('/api/jobs/profile');
  const { state, unsaved, stale, edit, reset, replace, keep } = useDraft(
    data.data,
    profileRevision,
    profileDraft,
  );
  useUnsaved('profile', unsaved);
  const [saving, setSaving] = useState(false);
  const [history, setHistory] = useState(false);
  const [message, setMessage] = useState<Message>(null);
  const [otherLanguage, setOtherLanguage] = useState(false);
  const problem = data.error && (
    <Notice>
      {uiText('jobs.profile_failed')} {data.error}
    </Notice>
  );
  if (!state || !data.data)
    return problem || <Loading label={uiText('jobs.loading_profile')} />;
  const form = state.value;
  const customLanguage =
    otherLanguage ||
    (Boolean(form.languageDefault) && !languageOptions.includes(form.languageDefault));
  const field = (
    key: keyof ProfileForm,
    label: string,
    options: { hint?: string; area?: boolean; type?: string } = {},
  ) => (
    <Field label={label} hint={options.hint}>
      {options.area ? (
        <textarea
          className="input jobs-list-input"
          dir="auto"
          value={form[key]}
          onChange={(event) => edit({ ...form, [key]: event.target.value })}
        />
      ) : (
        <Input
          type={options.type}
          dir={options.type ? undefined : 'auto'}
          value={form[key]}
          onChange={(event) => edit({ ...form, [key]: event.target.value })}
        />
      )}
    </Field>
  );
  return (
    <form
      className="jobs-panel form-stack"
      onSubmit={async (event) => {
        event.preventDefault();
        setSaving(true);
        setMessage(null);
        try {
          const saved = await send<JobProfileView>('/api/jobs/profile', 'PUT', {
            profile: fromForm(form, data.data!.profile.applyLimits),
            revision: state.base,
          });
          setMessage({ kind: 'success', text: uiText('jobs.profile_saved') });
          await pageDataCache.refresh('/api/jobs/profile', true);
          keep(saved, form);
          refreshAll();
        } catch (cause) {
          setMessage({ kind: 'error', text: errorMessage(cause) });
        } finally {
          setSaving(false);
        }
      }}
    >
      {problem}
      <p className="muted">{uiText('jobs.profile_hint')}</p>
      {stale && (
        <Notice kind="info">
          {uiText('jobs.profile_changed')}{' '}
          <Button type="button" size="sm" variant="ghost" onClick={reset}>
            {uiText('jobs.load_newer')}
          </Button>
        </Notice>
      )}
      {field('name', uiText('jobs.message_name'))}
      {field('intro', uiText('jobs.introduction'), {
        hint: uiText('jobs.one_line'),
        area: true,
      })}
      {field('location', uiText('jobs.location'))}
      {field('targetRoles', uiText('jobs.target_roles'), {
        hint: uiText('jobs.one_per_line'),
        area: true,
      })}
      {field('regions', uiText('common.regions'), {
        hint: uiText('jobs.one_per_line'),
        area: true,
      })}
      {field('languages', uiText('jobs.languages'), {
        hint: uiText('jobs.one_per_line'),
        area: true,
      })}
      <Field label={uiText('jobs.message_language')} hint={uiText('jobs.message_language_hint')}>
        {languageSelect(form.languageDefault, customLanguage, [], (tag) => {
          setOtherLanguage(tag === null);
          if (tag !== null) edit({ ...form, languageDefault: tag });
        })}
      </Field>
      {customLanguage &&
        field('languageDefault', uiText('jobs.language_tag'), { hint: uiText('jobs.tag_example') })}
      {field('byCountry', uiText('jobs.language_by_country'), {
        hint: uiText('jobs.country_hint'),
        area: true,
      })}
      {field('programmes', uiText('jobs.programmes'), {
        hint: uiText('jobs.programmes_hint'),
        area: true,
      })}
      {field('workAuthorization', uiText('jobs.work_authorization'))}
      {field('links', uiText('jobs.links'), { hint: uiText('jobs.links_hint'), area: true })}
      <div className="jobs-numbers">
        {field('daily', uiText('jobs.invites_day'), { type: 'number' })}
        {field('weekly', uiText('jobs.invites_week'), { type: 'number' })}
        {field('noAcceptDays', uiText('jobs.no_accept_days'), { type: 'number' })}
        {field('noReplyDays', uiText('jobs.no_reply_days'), { type: 'number' })}
        {field('followUpDays', uiText('jobs.follow_up_days'), { type: 'number' })}
        {field('waveSize', uiText('jobs.wave_size'), { type: 'number' })}
        {field('waveMax', uiText('jobs.per_company'), { type: 'number' })}
      </div>
      <p className="field-hint">{uiText('jobs.waves_explained')}</p>
      {message && <Notice kind={message.kind}>{message.text}</Notice>}
      <div className="jobs-actions">
        <Button type="submit" size="sm" disabled={saving}>
          {saving ? uiText('common.saving') : uiText('jobs.save_profile')}
        </Button>
        <Button type="button" size="sm" variant="ghost" onClick={reset}>
          {uiText('jobs.undo_changes')}
        </Button>
        <Button
          type="button"
          size="sm"
          variant="ghost"
          aria-expanded={history}
          onClick={() => setHistory(!history)}
        >
          {uiText('jobs.history')}
        </Button>
      </div>
      {history && (
        <History<{ profile: JobProfile }>
          key={data.data.revision}
          path="/api/jobs/profile/revisions"
          describe={(entry) => entry.data.profile.name || uiText('jobs.no_name')}
          onRestore={async (entry) => {
            const restored = await post<JobProfileView>(
              `/api/jobs/profile/revisions/${entry.id}/restore`,
            );
            await pageDataCache.refresh('/api/jobs/profile', true);
            replace(restored);
            refreshAll();
          }}
        />
      )}
    </form>
  );
}

type TemplateDraft = JobTemplate & { custom: boolean };

const templatesRevision = (view: JobTemplatesView) => view.revision;
const templatesDraft = (view: JobTemplatesView): TemplateDraft[] =>
  view.templates.map(({ language, body, greetings }) => ({
    language,
    body,
    greetings,
    custom: !languageOptions.includes(language),
  }));
const savedTemplate = ({ language, body, greetings }: TemplateDraft): JobTemplate => ({
  language: language.trim(),
  body,
  greetings: Object.fromEntries(
    Object.entries(greetings)
      .map(([key, value]) => [key, value.trim()] as const)
      .filter(([, value]) => value),
  ),
});

function Templates() {
  useInterfaceLanguage();
  const data = usePageData<JobTemplatesView>('/api/jobs/templates');
  const { state, unsaved, stale, edit, reset, keep } = useDraft(
    data.data,
    templatesRevision,
    templatesDraft,
  );
  useUnsaved('templates', unsaved);
  const [saving, setSaving] = useState(false);
  const [message, setMessage] = useState<Message>(null);
  const areas = useRef<Array<HTMLTextAreaElement | null>>([]);
  const problem = data.error && (
    <Notice>
      {uiText('jobs.templates_failed')} {data.error}
    </Notice>
  );
  if (!state || !data.data)
    return problem || <Loading label={uiText('jobs.loading_templates')} />;
  const list = state.value;
  const change = (index: number, value: Partial<TemplateDraft>) =>
    edit(list.map((entry, position) => (position === index ? { ...entry, ...value } : entry)));
  const insert = (index: number, name: string) => {
    const area = areas.current[index];
    const body = list[index]!.body;
    const token = `{${name}}`;
    const start = area?.selectionStart ?? body.length;
    const end = area?.selectionEnd ?? body.length;
    change(index, { body: body.slice(0, start) + token + body.slice(end) });
    requestAnimationFrame(() => {
      area?.focus();
      area?.setSelectionRange(start + token.length, start + token.length);
    });
  };
  return (
    <form
      className="jobs-panel form-stack"
      onSubmit={async (event) => {
        event.preventDefault();
        setSaving(true);
        setMessage(null);
        try {
          const saved = await send<JobTemplatesView>('/api/jobs/templates', 'PUT', {
            templates: list.map(savedTemplate),
            revision: state.base,
          });
          setMessage({ kind: 'success', text: uiText('jobs.templates_saved_short') });
          await pageDataCache.refresh('/api/jobs/templates', true);
          keep(saved, list);
          refreshAll();
        } catch (cause) {
          setMessage({ kind: 'error', text: errorMessage(cause) });
        } finally {
          setSaving(false);
        }
      }}
    >
      {problem}
      <p className="muted">
        {uiText('jobs.templates_intro')}
        {data.data.examples && uiText('jobs.examples')}
      </p>
      {stale && (
        <Notice kind="info">
          {uiText('jobs.templates_changed')}{' '}
          <Button type="button" size="sm" variant="ghost" onClick={reset}>
            {uiText('jobs.load_newer')}
          </Button>
        </Notice>
      )}
      {list.map((entry, index) => {
        const dir = textDirection(entry.language);
        const taken = list
          .filter((_, position) => position !== index)
          .map((other) => other.language);
        const unknown = unknownPlaceholders(entry.body);
        return (
          <fieldset key={index} className="saved-plan jobs-template">
            <div className="jobs-numbers">
              <Field label={uiText('jobs.language')}>
                {languageSelect(entry.language, entry.custom, taken, (tag) =>
                  change(index, tag === null ? { custom: true } : { language: tag, custom: false }),
                )}
              </Field>
              {entry.custom && (
                <Field label={uiText('jobs.language_tag')} hint={uiText('jobs.tag_example')}>
                  <Input
                    value={entry.language}
                    onChange={(event) => change(index, { language: event.target.value })}
                  />
                </Field>
              )}
            </div>
            <div className="jobs-numbers">
              {greetingFields.map(({ key, label }) => (
                <Field key={key} label={label}>
                  <Input
                    dir={dir}
                    value={entry.greetings[key] ?? ''}
                    onChange={(event) =>
                      change(index, {
                        greetings: { ...entry.greetings, [key]: event.target.value },
                      })
                    }
                  />
                </Field>
              ))}
            </div>
            <p className="field-hint">{uiText('jobs.greeting_times')}</p>
            <Field label={uiText('jobs.message')}>
              <textarea
                ref={(element) => {
                  areas.current[index] = element;
                }}
                className="input jobs-message"
                dir={dir}
                value={entry.body}
                onChange={(event) => change(index, { body: event.target.value })}
              />
            </Field>
            <div className="jobs-chips" role="group" aria-label={uiText('jobs.insert_field')}>
              {jobPlaceholders.map((name) => (
                <button
                  key={name}
                  type="button"
                  className="jobs-chip"
                  title={uiText('jobs.insert', { name })}
                  onClick={() => insert(index, name)}
                >
                  {placeholderLabels[name]}
                </button>
              ))}
            </div>
            {unknown.length > 0 && (
              <Notice>
                {uiText('jobs.cannot_fill')} {unknown.map((name) => `{${name}}`).join(', ')}
                {uiText('jobs.use_fields_above')}
              </Notice>
            )}
            <div className="jobs-actions">
              <Button
                type="button"
                size="sm"
                variant="ghost"
                onClick={() => edit(list.filter((_, position) => position !== index))}
              >
                {uiText('common.remove_4')}
              </Button>
            </div>
          </fieldset>
        );
      })}
      {message && <Notice kind={message.kind}>{message.text}</Notice>}
      <div className="jobs-actions">
        <Button type="submit" size="sm" disabled={saving}>
          {saving ? uiText('common.saving') : uiText('jobs.save_templates')}
        </Button>
        <Button
          type="button"
          size="sm"
          variant="ghost"
          onClick={() => edit([...list, { language: '', body: '', greetings: {}, custom: false }])}
        >
          {uiText('jobs.add_language')}
        </Button>
        <Button type="button" size="sm" variant="ghost" disabled={!unsaved} onClick={reset}>
          {uiText('jobs.undo_changes')}
        </Button>
      </div>
    </form>
  );
}

const kept: Array<{ name: View; panel: ReactNode }> = [
  { name: 'companies', panel: <Companies /> },
  { name: 'cvs', panel: <Cvs /> },
  { name: 'profile', panel: <Profile /> },
  { name: 'templates', panel: <Templates /> },
];

export function Jobs() {
  useInterfaceLanguage();
  const tabsId = useId();
  const [chosen, setView] = useState<View | null>(null);
  const setup = usePageData<JobSetup>('/api/jobs/setup');
  const cvs = usePageData<JobCv[]>('/api/jobs/cvs');
  const view = chosen ?? (cvs.data?.length ? 'postings' : 'cvs');
  const unsaved = useUnsavedJobs();
  const [opened, setOpened] = useState<ReadonlySet<View>>(new Set());
  if (!opened.has(view)) setOpened(new Set([...opened, view]));
  const label = (tab: View, name: string) =>
    unsaved.ids.some((id) => id.split(':')[0] === tab) ? (
      <>
        {name}{' '}
        <span className="jobs-unsaved" role="img" aria-label={uiText('common.unsaved')} />
      </>
    ) : (
      name
    );
  useEffect(
    () =>
      subscribeAppEvents(undefined, {
        open: refreshAll,
        error() {},
        message: (event) => {
          if (JSON.parse(event.data).type === 'jobs') refreshAll();
        },
      }),
    [],
  );
  return (
    <div className="content-page secondary-page jobs-page" data-analytics-private>
      {setup.data && <Checklist setup={setup.data} />}
      <Tabs
        id={tabsId}
        panelId={`${tabsId}-panel`}
        label={uiText('jobs.views')}
        className="jobs-views"
        value={view}
        items={[
          { value: 'postings', label: uiText('jobs.postings') },
          { value: 'companies', label: label('companies', uiText('jobs.companies')) },
          { value: 'cvs', label: label('cvs', uiText('jobs.cvs_tab')), count: cvs.data?.length },
          { value: 'profile', label: label('profile', uiText('jobs.profile')) },
          { value: 'automation', label: uiText('jobs.automation') },
          { value: 'templates', label: label('templates', uiText('jobs.templates')) },
          { value: 'sources', label: uiText('jobs.sources') },
          { value: 'helper', label: uiText('common.helper') },
        ]}
        onValueChange={setView}
      />
      <div id={`${tabsId}-panel`} role="tabpanel" aria-labelledby={`${tabsId}-${view}`}>
        <UnsavedJobs.Provider value={unsaved.mark}>
          {kept.map(
            ({ name, panel }) =>
              opened.has(name) && (
                <div key={name} hidden={view !== name}>
                  {panel}
                </div>
              ),
          )}
        </UnsavedJobs.Provider>
        {view === 'automation' && <Automation onSaved={refreshAll} />}
        {view === 'postings' && <Postings />}
        {view === 'sources' && <Sources />}
        {view === 'helper' && <Helper />}
      </div>
      {unsaved.dialog}
    </div>
  );
}
