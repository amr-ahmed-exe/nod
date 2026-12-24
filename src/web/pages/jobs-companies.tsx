import { useEffect, useId, useState } from 'react';
import {
  jobCompanyFilters,
  jobPersonStatuses,
  type JobCompaniesView,
  type JobCompany,
  type JobCompanyFilter,
  type JobCompanyView,
  type JobNoLuckResult,
  type JobDraft,
  type JobOpeningChoice,
  type JobOpeningOption,
  type JobOutcomeLabel,
  type JobPerson,
  type JobPersonStatus,
  type JobWaves,
} from '../../shared/job-companies';
import type { JobTemplatesView } from '../../shared/jobs';
import { ArrowLeft } from '../components/icons';
import { Tabs } from '../components/tabs';
import { Button, Loading, Notice } from '../components/ui';
import { Checkbox } from '../components/check-controls';
import { usePageData } from '../hooks/use-page-data';
import { api, errorMessage, post } from '../lib/api';
import { refusal } from '../lib/refusal';
import { copyContent } from '../lib/clipboard';
import { formatDateTime, useDateFormat } from '../lib/date-format';
import { pageDataCache } from '../lib/page-data-cache';
import { languageName, textDirection } from './jobs-language';
import { DeleteButton, JobSearch, useKept } from './jobs-list';
import { useUnsaved } from './jobs-unsaved';
import { AddPerson, MergeCompany } from './jobs-manage';
import { OpeningSelect, openingHint } from './jobs-opening';
import { PostingCard } from './jobs-postings';
import { clearedBy, StatusBack } from './jobs-status-back';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

type Message = { kind: 'info' | 'success' | 'error'; text: string } | null;
type Limits = JobCompaniesView['limits'];

let listPath = '';
let companyPath = '';

export function refreshCompanies() {
  if (listPath) void pageDataCache.refresh(listPath, true);
  if (companyPath) void pageDataCache.refresh(companyPath, true);
}

const filterLabels: Record<JobCompanyFilter, string> = {
  get all() {
    return uiText('common.all');
  },
  get waiting() {
    return uiText('jobs.waiting_accept');
  },
  get to_ask() {
    return uiText('jobs.to_ask');
  },
  get asked() {
    return uiText('jobs.asked_no_reply');
  },
  get replied() {
    return uiText('jobs.replied');
  },
  get next_wave() {
    return uiText('jobs.next_wave');
  },
  get no_luck() {
    return uiText('jobs.no_luck');
  },
};
const emptyText: Record<JobCompanyFilter, string> = {
  get all() {
    return uiText('jobs.empty_all');
  },
  get waiting() {
    return uiText('jobs.empty_waiting');
  },
  get to_ask() {
    return uiText('jobs.empty_to_ask');
  },
  get asked() {
    return uiText('jobs.empty_asked');
  },
  get replied() {
    return uiText('jobs.empty_replied');
  },
  get next_wave() {
    return uiText('jobs.empty_next_wave');
  },
  get no_luck() {
    return uiText('jobs.empty_no_luck');
  },
};
const statusLabels: Record<JobPersonStatus, string> = {
  get invited() {
    return uiText('jobs.invited');
  },
  get accepted() {
    return uiText('jobs.accepted');
  },
  get asked() {
    return uiText('jobs.asked');
  },
  get replied() {
    return uiText('jobs.replied');
  },
  get referred() {
    return uiText('jobs.referred');
  },
  get declined() {
    return uiText('jobs.declined');
  },
};

const draftStateLabels: Record<JobDraft['state'], string> = {
  get filled() {
    return uiText('jobs.template_filled');
  },
  get tailoring() {
    return uiText('jobs.tailoring');
  },
  get tailored() {
    return uiText('jobs.tailored');
  },
  get failed() {
    return uiText('jobs.not_tailored');
  },
  get edited() {
    return uiText('jobs.edited');
  },
  get missing() {
    return uiText('jobs.needs_details');
  },
};

const people = (count: number) => uiText('jobs.people_count', { count });

function waveText(waves: JobWaves, format: ReturnType<typeof useDateFormat>) {
  const limit = waves.today >= waves.daily ? 'jobs.invite_later' : 'jobs.invite_next_week';
  const invite = (wave: string) =>
    waves.more
      ? uiText('jobs.invite_today', {
          wave,
          people: uiText('jobs.more_people', { count: waves.more }),
        })
      : uiText(limit, { wave, people: uiText('jobs.more_people', { count: waves.left }) });
  if (waves.state === 'open') return invite(uiText('jobs.wave', { wave: waves.wave }));
  if (waves.state === 'next') return invite(uiText('jobs.wave_can_start', { wave: waves.wave }));
  if (waves.state === 'stopped') return uiText('jobs.waves_stopped');
  if (waves.state === 'done') return uiText('jobs.waves_done', { max: waves.max });
  return `${uiText('jobs.wave_full', { wave: waves.wave })} ${
    waves.until
      ? uiText('jobs.next_wave_on', { date: formatDateTime(waves.until, format) })
      : waves.owed
        ? uiText('jobs.waits_for_you', { people: people(waves.owed) })
        : uiText('jobs.waits_for_invited')
  }`;
}

function invitesText(invites: { today: number; week: number; daily: number; weekly: number }) {
  const counts = uiText('jobs.invites_counts', invites);
  if (invites.today > invites.daily || invites.week > invites.weekly)
    return `${counts} ${uiText(invites.today > invites.daily ? 'jobs.over_daily' : 'jobs.over_weekly')}`;
  return counts;
}

function peopleText(counts: JobCompany['counts']) {
  if (!counts.invited) return uiText('jobs.nobody_invited');
  return [
    uiText('jobs.count_invited', { count: counts.invited }),
    uiText('jobs.count_accepted', { count: counts.accepted }),
    uiText('jobs.count_asked', { count: counts.asked }),
    uiText('jobs.count_replied', { count: counts.replied }),
    ...(counts.referred ? [uiText('jobs.count_referred', { count: counts.referred })] : []),
  ].join(' · ');
}

function postingsText(company: JobCompany) {
  return company.openPostings
    ? uiText('jobs.open_postings', { count: company.openPostings })
    : uiText('jobs.no_open_postings');
}

const outcomeLabels: Record<JobOutcomeLabel, string> = {
  get interview() {
    return uiText('jobs.interview');
  },
  get rejection() {
    return uiText('jobs.rejected');
  },
  get other() {
    return uiText('jobs.email_reply');
  },
};
const outcomeWords: Record<JobOutcomeLabel, string> = {
  get interview() {
    return uiText('jobs.interview_invite');
  },
  get rejection() {
    return uiText('jobs.rejection');
  },
  get other() {
    return uiText('jobs.a_reply');
  },
};

function ReplyBadges({ company }: { company: JobCompany }) {
  useInterfaceLanguage();
  return (
    <>
      {company.outcome && (
        <span
          className={`jobs-badge${company.outcome.label === 'interview' ? ' jobs-badge-main' : company.outcome.label === 'rejection' ? ' jobs-badge-warning' : ''}`}
          title={uiText('jobs.last_email')}
        >
          {outcomeLabels[company.outcome.label]}
        </span>
      )}
      {company.followUps > 0 && (
        <span className="jobs-badge jobs-badge-warning">
          {uiText('jobs.follow_ups', { count: company.followUps })}
        </span>
      )}
    </>
  );
}

function NoLuckBadge({ company }: { company: JobCompany }) {
  useInterfaceLanguage();
  if (!company.noLuck.value) return null;
  return (
    <span className="jobs-badge jobs-badge-warning">
      {company.noLuck.by === 'owner'
        ? uiText('jobs.no_luck')
        : company.noLuck.by === 'helper'
          ? uiText('jobs.no_luck_helper')
          : uiText('jobs.no_luck_auto')}
    </span>
  );
}

function CompanyCard({ company, onOpen }: { company: JobCompany; onOpen(id: string): void }) {
  useInterfaceLanguage();
  const format = useDateFormat();
  return (
    <article className="saved-plan jobs-company">
      <div className="saved-plan-title">
        <h2 dir="auto">
          <button type="button" className="jobs-link-button" onClick={() => onOpen(company.id)}>
            {company.name}
          </button>
        </h2>
        {company.bestScore !== null && (
          <span className="jobs-badge jobs-badge-main" title={uiText('jobs.best_score')}>
            {company.bestScore.toFixed(1)}
          </span>
        )}
        <NoLuckBadge company={company} />
        <ReplyBadges company={company} />
      </div>
      <p className="jobs-meta">
        {postingsText(company)} · {peopleText(company.counts)}
      </p>
      {!company.noLuck.value && <p className="jobs-meta">{waveText(company.waves, format)}</p>}
      {company.applyChat && <p className="jobs-meta">{applyChatText(company.applyChat)}</p>}
    </article>
  );
}

function CompanyList({
  filter,
  onFilter,
  onOpen,
}: {
  filter: JobCompanyFilter;
  onFilter(filter: JobCompanyFilter): void;
  onOpen(id: string): void;
}) {
  useInterfaceLanguage();
  const tabsId = useId();
  const [search, setSearch] = useState('');
  const [limit, setLimit] = useState(100);
  const query = new URLSearchParams({ filter, limit: String(limit) });
  if (search) query.set('search', search);
  const path = `/api/jobs/companies?${query}`;
  useEffect(() => {
    listPath = path;
    return () => {
      listPath = '';
    };
  }, [path]);
  const data = usePageData<JobCompaniesView>(path);
  const view = useKept(data.data, filter);
  return (
    <div className="jobs-panel">
      <AddPerson onAdded={(person) => onOpen(person.companyId)} />
      <div className="jobs-filters">
        <Tabs
          id={tabsId}
          panelId={`${tabsId}-list`}
          label={uiText('jobs.company_filter')}
          size="compact"
          variant="underline"
          value={filter}
          items={jobCompanyFilters.map((value) => ({
            value,
            label: filterLabels[value],
            count: view?.counts[value],
          }))}
          onValueChange={(value) => {
            onFilter(value);
            setLimit(100);
          }}
        />
        <JobSearch
          label={uiText('jobs.search_companies')}
          onSearch={(value) => {
            setSearch(value);
            setLimit(100);
          }}
        />
      </div>
      <div id={`${tabsId}-list`} role="tabpanel" aria-labelledby={`${tabsId}-${filter}`}>
        {view && <p className="jobs-meta jobs-invites">{invitesText(view.invites)}</p>}
        {data.error ? (
          <Notice>
            {uiText('jobs.companies_failed')} {data.error}
          </Notice>
        ) : !view ? (
          <Loading label={uiText('jobs.companies_loading')} />
        ) : view.companies.length ? (
          <div className="saved-plan-list" aria-busy={!data.data}>
            {view.companies.map((company) => (
              <CompanyCard key={company.id} company={company} onOpen={onOpen} />
            ))}
            {view.companies.length < view.total && (
              <Button size="sm" variant="ghost" onClick={() => setLimit(limit + 100)}>
                {uiText('jobs.show_more_of', { shown: view.companies.length, total: view.total })}
              </Button>
            )}
          </div>
        ) : (
          <p className="muted">{search ? uiText('jobs.no_match') : emptyText[filter]}</p>
        )}
      </div>
    </div>
  );
}

function DraftBox({
  person,
  languages,
  onChanged,
}: {
  person: JobPerson;
  languages: string[];
  onChanged(): void;
}) {
  useInterfaceLanguage();
  const draft = person.draftInfo;
  const [editing, setEditing] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [copied, setCopied] = useState(false);
  const languageId = useId();
  useUnsaved(`companies:${person.id}`, editing !== null && editing !== draft?.raw);
  const run = async (work: () => Promise<void>) => {
    setBusy(true);
    setError('');
    try {
      await work();
    } catch (cause) {
      setError(refusal(cause));
    } finally {
      setBusy(false);
      onChanged();
    }
  };
  const remake = () =>
    run(async () => {
      const result = await api<{ person: JobPerson; missing: string[] }>(
        `/api/jobs/people/${person.id}/draft`,
        { method: 'POST', body: JSON.stringify({ draftRevision: person.draftRevision }) },
      );
      if (result.missing.length) setError(missingText(result.missing));
    });
  const switchLanguage = (language: string) =>
    run(async () => {
      await api(`/api/jobs/people/${person.id}`, {
        method: 'PATCH',
        body: JSON.stringify({ language, revision: person.revision }),
      });
    });
  const save = (text: string) =>
    run(async () => {
      await api(`/api/jobs/people/${person.id}/draft`, {
        method: 'PUT',
        body: JSON.stringify({ text, draftRevision: person.draftRevision }),
      });
      setEditing((now) => (now === text ? null : now));
    });
  const choices = [...new Set([...languages, ...(person.language ? [person.language] : [])])];
  return (
    <div className="jobs-draft">
      <div className="jobs-draft-head">
        <h4>{uiText('jobs.prepared_message')}</h4>
        {draft && <span className="jobs-badge">{draftStateLabels[draft.state]}</span>}
        {draft?.language && <span className="jobs-meta">{languageName(draft.language)}</span>}
      </div>
      {editing !== null ? (
        <>
          <textarea
            className="input jobs-message"
            dir={textDirection(draft?.language ?? '')}
            value={editing}
            aria-label={uiText('jobs.message')}
            onChange={(event) => setEditing(event.target.value)}
          />
          <p className="field-hint">
            {'{greeting}'} {uiText('jobs.becomes_greeting')}
          </p>
          <div className="jobs-actions">
            <Button size="sm" disabled={busy || !editing.trim()} onClick={() => void save(editing)}>
              {busy ? uiText('common.saving') : uiText('jobs.save_message')}
            </Button>
            <Button size="sm" variant="ghost" disabled={busy} onClick={() => setEditing(null)}>
              {uiText('common.cancel')}
            </Button>
          </div>
        </>
      ) : draft?.text ? (
        <p className="jobs-draft-text" dir={textDirection(draft.language)}>
          {draft.text}
        </p>
      ) : (
        <p className="muted">
          {draft?.state === 'missing' ? missingText(draft.missing) : uiText('jobs.referral_here')}
        </p>
      )}
      {draft?.note && editing === null && (
        <p className="jobs-meta" dir="auto">
          {uiText('jobs.what_changed')} {draft.note}
        </p>
      )}
      {draft?.reason && editing === null && <p className="jobs-meta">{draft.reason}</p>}
      {editing === null && (
        <div className="jobs-actions">
          {draft?.text && (
            <Button
              size="sm"
              variant="secondary"
              onClick={async () => {
                try {
                  await copyContent(draft.text);
                  setCopied(true);
                } catch (cause) {
                  setError(uiText('jobs.copy_failed', { value1: errorMessage(cause) }));
                }
              }}
            >
              {copied ? uiText('common.copied') : uiText('common.copy')}
            </Button>
          )}
          {draft?.raw && (
            <Button size="sm" variant="ghost" disabled={busy} onClick={() => setEditing(draft.raw)}>
              {uiText('common.edit_5')}
            </Button>
          )}
          <Button size="sm" variant="ghost" disabled={busy} onClick={() => void remake()}>
            {draft?.text ? uiText('jobs.remake') : uiText('jobs.make_it')}
          </Button>
          {choices.length > 0 && (
            <label className="jobs-inline-field" htmlFor={languageId}>
              <span>{uiText('jobs.language')}</span>
              <select
                id={languageId}
                className="input"
                value={person.language}
                disabled={busy}
                onChange={(event) => void switchLanguage(event.target.value)}
              >
                <option value="">{uiText('common.automatic')}</option>
                {choices.map((tag) => (
                  <option key={tag} value={tag}>
                    {languageName(tag)}
                  </option>
                ))}
              </select>
            </label>
          )}
        </div>
      )}
      {draft?.state === 'edited' && editing === null && (
        <p className="field-hint">{uiText('jobs.replaces_edits')}</p>
      )}
      {error && <Notice>{error}</Notice>}
    </div>
  );
}

function missingText(missing: string[]) {
  return missing.includes('template')
    ? uiText('jobs.save_template_first')
    : uiText('jobs.needs_fields', { fields: missing.map((name) => `{${name}}`).join(', ') });
}

function PersonCard({
  person,
  openings,
  languages,
  onChanged,
}: {
  person: JobPerson;
  openings: JobOpeningOption[];
  languages: string[];
  onChanged(): void;
}) {
  useInterfaceLanguage();
  const format = useDateFormat();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const statusId = useId();
  const send = async (path: string, method: 'PATCH' | 'PUT' | 'DELETE', body?: unknown) => {
    setBusy(true);
    setError('');
    try {
      await api(path, { method, ...(body ? { body: JSON.stringify(body) } : {}) });
    } catch (cause) {
      setError(refusal(cause));
    } finally {
      setBusy(false);
      onChanged();
    }
  };
  const move = (status: JobPersonStatus) =>
    send(`/api/jobs/people/${person.id}`, 'PATCH', { status, revision: person.revision });
  const [back, setBack] = useState<JobPersonStatus | null>(null);
  const label = (status: JobPersonStatus) => statusLabels[status];
  const pick = (status: JobPersonStatus) => {
    if (clearedBy(person, status, label).length) setBack(status);
    else void move(status);
  };
  const follow = (state: 'done' | 'dismissed') =>
    send(`/api/jobs/people/${person.id}/follow-up`, 'PUT', { state });
  const ask = (opening: JobOpeningChoice | null) => {
    if (opening)
      void send(`/api/jobs/people/${person.id}`, 'PATCH', { opening, revision: person.revision });
  };
  const unasked = person.status === 'invited' || person.status === 'accepted';
  const hint = unasked ? openingHint(person) : '';
  return (
    <article className="saved-plan jobs-person">
      <div className="saved-plan-title">
        <h3 dir="auto">{person.name || person.profileKey}</h3>
        <span className="jobs-badge">{statusLabels[person.status]}</span>
      </div>
      {person.headline && (
        <p className="jobs-posting-place" dir="auto">
          {person.headline}
        </p>
      )}
      {person.statusAt && (
        <p className="jobs-meta">
          {statusLabels[person.status]}{' '}
          <time dateTime={person.statusAt}>{formatDateTime(person.statusAt, format)}</time>
          {!unasked &&
            person.opening &&
            uiText('jobs.about_opening', { name: person.opening.name })}
        </p>
      )}
      {unasked && (
        <div className="jobs-actions">
          <OpeningSelect
            label={uiText('jobs.ask_about')}
            opening={person.opening}
            openings={openings}
            disabled={busy}
            onChoose={ask}
          />
        </div>
      )}
      {hint && <p className="jobs-meta">{hint}</p>}
      <div className="jobs-actions jobs-person-actions">
        <Button
          size="sm"
          variant="secondary"
          render={<a href={person.profileUrl} target="_blank" rel="noopener noreferrer" />}
        >
          {uiText('jobs.open_profile')}
        </Button>
        {person.messageUrl && (
          <Button
            size="sm"
            variant="secondary"
            render={<a href={person.messageUrl} target="_blank" rel="noopener noreferrer" />}
          >
            {uiText('jobs.message')}
          </Button>
        )}
        <label className="jobs-inline-field" htmlFor={statusId}>
          <span>{uiText('common.status')}</span>
          <select
            id={statusId}
            className="input"
            value={back ?? person.status}
            disabled={busy}
            onChange={(event) => pick(event.target.value as JobPersonStatus)}
          >
            {jobPersonStatuses.map((status) => (
              <option key={status} value={status}>
                {statusLabels[status]}
              </option>
            ))}
          </select>
        </label>
      </div>
      {back && (
        <StatusBack
          person={person}
          back={back}
          label={label}
          busy={busy}
          onConfirm={() => {
            setBack(null);
            void move(back);
          }}
          onKeep={() => setBack(null)}
        />
      )}
      {person.followUp && (
        <div className="jobs-follow-up">
          {person.followUp.state === 'due' && (
            <span className="jobs-badge jobs-badge-warning">{uiText('jobs.follow_up_due')}</span>
          )}
          <span className="jobs-meta">
            {person.followUp.state === 'waiting'
              ? uiText('jobs.follow_up_on', { value1: formatDateTime(person.followUp.at, format) })
              : person.followUp.state === 'due'
                ? uiText('jobs.no_reply_since')
                : uiText(
                    person.followUp.state === 'done'
                      ? 'jobs.follow_up_done_on'
                      : 'jobs.follow_up_dismissed_on',
                    { date: formatDateTime(person.followUp.at, format) },
                  )}
          </span>
          {(person.followUp.state === 'due' || person.followUp.state === 'waiting') && (
            <div className="jobs-actions">
              <Button
                size="sm"
                variant="secondary"
                disabled={busy}
                onClick={() => void follow('done')}
              >
                {uiText('jobs.followed_up')}
              </Button>
              <Button
                size="sm"
                variant="ghost"
                disabled={busy}
                onClick={() => void follow('dismissed')}
              >
                {uiText('common.dismiss')}
              </Button>
            </div>
          )}
        </div>
      )}
      {(person.draftInfo || person.status === 'accepted') && (
        <DraftBox person={person} languages={languages} onChanged={onChanged} />
      )}
      <div className="jobs-actions">
        <DeleteButton
          confirm={uiText('jobs.delete_person')}
          disabled={busy}
          onDelete={() => void send(`/api/jobs/people/${person.id}`, 'DELETE')}
        />
      </div>
      {error && <Notice>{error}</Notice>}
    </article>
  );
}

function noLuckText(company: JobCompany, limits: Limits, format: ReturnType<typeof useDateFormat>) {
  const date = company.noLuck.since ? formatDateTime(company.noLuck.since, format) : '';
  const rule = uiText('jobs.rule', {
    people: people(limits.waves.max),
    acceptDays: uiText('jobs.days', { count: limits.noAcceptDays }),
    replyDays: uiText('jobs.days', { count: limits.noReplyDays }),
  });
  const applies = uiText('jobs.applies', {
    companies: uiText('jobs.companies_count', { count: limits.apply.daily }),
  });
  const on = date ? uiText('jobs.on_date', { date }) : '';
  if (company.noLuck.choice === 'no_luck' && company.noLuck.by === 'helper')
    return uiText('jobs.helper_no_luck', { since: on });
  if (company.noLuck.choice === 'no_luck') return uiText('jobs.you_marked_no_luck', { since: on });
  if (company.noLuck.choice === 'keep_trying') return uiText('jobs.keeping_open');
  if (company.noLuck.value)
    return uiText('jobs.counts_no_luck', {
      since: date ? uiText('jobs.since_date', { date }) : '',
      rule,
      applies,
    });
  return uiText('jobs.counts_rule', { rule, applies });
}

const progressLabels = {
  working: 'jobs.progress_working',
  needs_you: 'jobs.progress_needs_you',
  done: 'jobs.progress_done',
} as const;

function applyChatText(chat: JobCompany['applyChat']) {
  if (!chat) return '';
  const who = uiText(chat.by === 'rule' ? 'jobs.started_automatically' : 'jobs.ticked');
  if (chat.state === 'starting') return uiText('jobs.chat_opening', { who });
  if (chat.state === 'lost') return uiText('jobs.chat_lost', { who });
  return uiText('jobs.apply_chat_state', {
    who,
    value2: uiText(progressLabels[chat.progress ?? 'working']),
  });
}

function CompanyDetail({ id, onBack }: { id: string; onBack(): void }) {
  useInterfaceLanguage();
  const format = useDateFormat();
  const path = `/api/jobs/companies/${id}`;
  useEffect(() => {
    companyPath = path;
    return () => {
      companyPath = '';
    };
  }, [path]);
  const data = usePageData<JobCompanyView>(path);
  const templates = usePageData<JobTemplatesView>('/api/jobs/templates');
  const languages = templates.data?.examples
    ? []
    : (templates.data?.templates.map((entry) => entry.language) ?? []);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<Message>(null);
  const refresh = () => {
    void data.refresh();
    if (listPath) void pageDataCache.refresh(listPath, true);
  };
  const choose = async (noLuck: boolean | null) => {
    setBusy(true);
    setMessage(null);
    try {
      const result = await api<JobNoLuckResult>(`${path}/no-luck`, {
        method: 'PUT',
        body: JSON.stringify(
          noLuck === true ? { noLuck } : { noLuck, revision: data.data?.revision ?? 0 },
        ),
      });
      data.update(() => result.company);
      if (result.apply?.state === 'started')
        setMessage({ kind: 'info', text: uiText('jobs.chat_opened') });
      else if (result.apply?.state === 'needs_you')
        setMessage({
          kind: 'info',
          text: uiText('jobs.chat_waiting'),
        });
      else if (result.apply?.state === 'resumed')
        setMessage({
          kind: 'info',
          text: uiText('jobs.tick_passed'),
        });
      else if (result.apply?.state === 'failed')
        setMessage({
          kind: 'error',
          text: uiText('jobs.chat_failed', { error: result.apply.error }),
        });
    } catch (cause) {
      setMessage({ kind: 'error', text: refusal(cause) });
    } finally {
      setBusy(false);
      refresh();
    }
  };
  const choosePosition = async (opening: JobOpeningChoice | null) => {
    setBusy(true);
    setMessage(null);
    try {
      const result = await api<JobCompanyView>(`${path}/opening`, {
        method: 'PUT',
        body: JSON.stringify({ opening }),
      });
      data.update(() => result);
    } catch (cause) {
      setMessage({ kind: 'error', text: refusal(cause) });
    } finally {
      setBusy(false);
      refresh();
    }
  };
  const rework = async (change: 'merge' | 'apart', body: object, done: string) => {
    setBusy(true);
    setMessage(null);
    try {
      const result = await post<JobCompanyView>(`${path}/${change}`, body);
      data.update(() => result);
      setMessage({ kind: 'success', text: done });
    } catch (cause) {
      setMessage({ kind: 'error', text: refusal(cause) });
    } finally {
      setBusy(false);
      refresh();
    }
  };
  const remove = async () => {
    setBusy(true);
    setMessage(null);
    try {
      await api(path, { method: 'DELETE' });
      if (listPath) void pageDataCache.refresh(listPath, true);
      onBack();
    } catch (cause) {
      setMessage({ kind: 'error', text: refusal(cause) });
      setBusy(false);
    }
  };
  const back = (
    <div>
      <Button size="sm" variant="ghost" onClick={onBack}>
        <ArrowLeft size={16} aria-hidden="true" />
        {uiText('jobs.companies')}
      </Button>
    </div>
  );
  const problem = data.error && (
    <Notice>
      {uiText('jobs.company_failed')} {data.error}
    </Notice>
  );
  if (!data.data)
    return (
      <div className="jobs-panel">
        {back}
        {problem || <Loading label={uiText('jobs.company_loading')} />}
      </div>
    );
  const company = data.data;
  const ticked = company.noLuck.choice === 'no_luck';
  const chat = company.applyChat;
  return (
    <div className="jobs-panel">
      {back}
      {problem}
      <section className="saved-plan jobs-company-head" aria-labelledby={`${id}-title`}>
        <div className="saved-plan-title">
          <h2 id={`${id}-title`} dir="auto">
            {company.name}
          </h2>
          <NoLuckBadge company={company} />
          <ReplyBadges company={company} />
        </div>
        {company.aliases.map((name) => (
          <div key={name} className="jobs-actions jobs-alias">
            <span className="jobs-meta" dir="auto">
              {uiText('jobs.also_saved_as', { name })}
            </span>
            <DeleteButton
              label={uiText('jobs.not_the_same')}
              confirm={uiText('jobs.keep_apart', { name })}
              disabled={busy}
              onDelete={() => void rework('apart', { name }, uiText('jobs.kept_apart', { name }))}
            />
          </div>
        ))}
        {company.outcome && (
          <p className="jobs-meta">
            {uiText('jobs.last_email', {
              date: formatDateTime(company.outcome.at, format),
              kind: outcomeWords[company.outcome.label],
            })}
          </p>
        )}
        <p className="jobs-meta">
          {postingsText(company)} · {peopleText(company.counts)}
          {company.careersUrl && /^https?:\/\//i.test(company.careersUrl) && (
            <>
              {' · '}
              <a href={company.careersUrl} target="_blank" rel="noopener noreferrer">
                {uiText('jobs.careers_page')}
              </a>
            </>
          )}
          {company.linkedinUrl && (
            <>
              {' · '}
              <a href={company.linkedinUrl} target="_blank" rel="noopener noreferrer">
                {uiText('jobs.linkedin_page')}
              </a>
            </>
          )}
          {' · '}
          <a href={company.peopleLink.url} target="_blank" rel="noopener noreferrer">
            {uiText(company.peopleLink.page ? 'jobs.people_on_linkedin' : 'jobs.find_on_linkedin')}
          </a>
        </p>
        {!company.noLuck.value && <p className="jobs-meta">{waveText(company.waves, format)}</p>}
        <p className="jobs-meta">{invitesText(company.waves)}</p>
        <div className="jobs-actions">
          <OpeningSelect
            label={uiText('jobs.invite_for')}
            opening={company.opening}
            openings={company.openings}
            automatic
            disabled={busy}
            onChoose={(opening) => void choosePosition(opening)}
          />
        </div>
        <label className="jobs-tick">
          <Checkbox
            checked={ticked}
            disabled={busy}
            onCheckedChange={(checked) => void choose(checked)}
          />
          <span>{uiText('jobs.no_luck_apply')}</span>
        </label>
        <p className="jobs-meta">{noLuckText(company, company.limits, format)}</p>
        {chat && <p className="jobs-meta">{applyChatText(chat)}</p>}
        <div className="jobs-actions">
          {chat?.state === 'open' && (
            <Button
              size="sm"
              variant="secondary"
              onClick={() =>
                window.dispatchEvent(
                  new CustomEvent('nod:open-chat', { detail: { taskId: chat.id } }),
                )
              }
            >
              {uiText('jobs.open_apply_chat')}
            </Button>
          )}
          {ticked && (!chat || chat.state === 'lost') && (
            <Button size="sm" variant="secondary" disabled={busy} onClick={() => void choose(true)}>
              {uiText('jobs.start_apply_chat')}
            </Button>
          )}
          {company.noLuck.choice === 'auto' && company.noLuck.value && (
            <Button size="sm" variant="ghost" disabled={busy} onClick={() => void choose(false)}>
              {uiText('jobs.keep_trying')}
            </Button>
          )}
          {company.noLuck.choice !== 'auto' && (
            <Button size="sm" variant="ghost" disabled={busy} onClick={() => void choose(null)}>
              {uiText('jobs.let_nod_decide')}
            </Button>
          )}
          <MergeCompany
            company={company}
            busy={busy}
            onMerge={(from) => void rework('merge', { from }, uiText('jobs.merged'))}
          />
          <DeleteButton
            confirm={uiText('jobs.delete_company', { name: company.name })}
            disabled={busy}
            onDelete={() => void remove()}
          />
        </div>
        {message && <Notice kind={message.kind}>{message.text}</Notice>}
      </section>
      <section className="jobs-company-section" aria-labelledby={`${id}-people`}>
        <h2 id={`${id}-people`}>{uiText('jobs.people')}</h2>
        <AddPerson company={company} onAdded={refresh} />
        {company.people.length ? (
          <div className="saved-plan-list">
            {company.people.map((person) => (
              <PersonCard
                key={person.id}
                person={person}
                openings={company.openings}
                languages={languages}
                onChanged={refresh}
              />
            ))}
          </div>
        ) : (
          <p className="muted">{uiText('jobs.nobody_here')}</p>
        )}
      </section>
      <section className="jobs-company-section" aria-labelledby={`${id}-postings`}>
        <h2 id={`${id}-postings`}>{uiText('jobs.postings')}</h2>
        {company.postings.length ? (
          <div className="saved-plan-list">
            {company.postings.map((posting) => (
              <PostingCard key={posting.id} posting={posting} onChanged={refresh} />
            ))}
          </div>
        ) : (
          <p className="muted">{uiText('jobs.no_company_postings')}</p>
        )}
      </section>
    </div>
  );
}

export function Companies() {
  const [filter, setFilter] = useState<JobCompanyFilter>('all');
  const [open, setOpen] = useState<string | null>(null);
  return open ? (
    <CompanyDetail id={open} onBack={() => setOpen(null)} />
  ) : (
    <CompanyList filter={filter} onFilter={setFilter} onOpen={setOpen} />
  );
}
