import { useState } from 'react';
import type { JobAcceptsView } from '../../shared/job-mail';
import { Button, Notice } from '../components/ui';
import { usePageData } from '../hooks/use-page-data';
import { api, errorMessage } from '../lib/api';
import { formatDateTime, useDateFormat } from '../lib/date-format';
import { pageDataCache } from '../lib/page-data-cache';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

const acceptsPath = '/api/jobs/accepts';

type Accept = JobAcceptsView['accepts'][number];

export function refreshJobAccepts() {
  void pageDataCache.refresh(acceptsPath, true);
}

const wordsOf = (name: string) => new Set(name.toLowerCase().split(/\s+/).filter(Boolean));

function UnmatchedAccept({
  accept,
  people,
  onResolved,
}: {
  accept: Accept;
  people: JobAcceptsView['people'];
  onResolved(view: JobAcceptsView): void;
}) {
  const format = useDateFormat();
  const [personId, setPersonId] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const name = accept.name || uiText('jobs.accept_nameless');
  const words = wordsOf(accept.name);
  const likely = (person: { name: string }) =>
    [...wordsOf(person.name)].filter((word) => words.has(word)).length;
  const resolve = async (method: 'POST' | 'DELETE', body?: unknown) => {
    setBusy(true);
    setError('');
    try {
      onResolved(
        await api<JobAcceptsView>(`${acceptsPath}/${accept.id}`, {
          method,
          ...(body ? { body: JSON.stringify(body) } : {}),
        }),
      );
    } catch (cause) {
      setError(errorMessage(cause));
      setBusy(false);
      refreshJobAccepts();
    }
  };
  return (
    <li>
      <div>
        <span dir="auto">{name}</span>{' '}
        <span className="jobs-meta">
          {uiText('jobs.accepted_on', { time: formatDateTime(accept.at, format) })}
        </span>
      </div>
      <div className="jobs-actions">
        {people.length > 0 && (
          <>
            <select
              className="input"
              aria-label={uiText('jobs.accept_person', { name })}
              value={personId}
              disabled={busy}
              onChange={(event) => setPersonId(event.target.value)}
            >
              <option value="">{uiText('jobs.accept_choose')}</option>
              {[...people]
                .sort((a, b) => likely(b) - likely(a))
                .map((person) => (
                  <option key={person.id} value={person.id}>
                    {person.name} · {person.company}
                  </option>
                ))}
            </select>
            <Button
              size="sm"
              disabled={busy || !personId}
              onClick={() => void resolve('POST', { personId })}
            >
              {uiText('jobs.accept_confirm')}
            </Button>
          </>
        )}
        <Button size="sm" variant="ghost" disabled={busy} onClick={() => void resolve('DELETE')}>
          {uiText('jobs.accept_dismiss')}
        </Button>
      </div>
      {error && <Notice>{error}</Notice>}
    </li>
  );
}

export function JobAccepts() {
  useInterfaceLanguage();
  const data = usePageData<JobAcceptsView>(acceptsPath);
  if (data.error)
    return (
      <Notice>
        {uiText('jobs.accepts_failed')} {data.error}
      </Notice>
    );
  if (!data.data?.accepts.length) return null;
  const { accepts, people } = data.data;
  return (
    <>
      <h3>{uiText('jobs.accepts_title')}</h3>
      <p className="jobs-meta">{uiText('jobs.accepts_intro')}</p>
      <ul className="jobs-accepts" role="list">
        {accepts.map((accept) => (
          <UnmatchedAccept
            key={accept.id}
            accept={accept}
            people={people}
            onResolved={(view) => data.update(() => view)}
          />
        ))}
      </ul>
    </>
  );
}
