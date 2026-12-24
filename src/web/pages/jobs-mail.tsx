import { useState } from 'react';
import type { JobMailCount, JobMailView } from '../../shared/job-mail';
import { Button, Field, Loading, Notice } from '../components/ui';
import { usePageData } from '../hooks/use-page-data';
import { api, ApiError, errorMessage, post } from '../lib/api';
import { formatDateTime, useDateFormat } from '../lib/date-format';
import { pageDataCache } from '../lib/page-data-cache';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';
import { JobAccepts, refreshJobAccepts } from './jobs-accepts';

const mailPath = '/api/jobs/mail';

export function refreshJobMail() {
  void pageDataCache.refresh(mailPath, true);
  refreshJobAccepts();
}

const countLabels: Array<[JobMailCount, string]> = [
  ['accepted', 'jobs.mail_accepted'],
  ['personReplies', 'jobs.mail_person_replies'],
  ['employerReplies', 'jobs.mail_employer_replies'],
  ['already', 'jobs.mail_already'],
  ['seenBefore', 'jobs.mail_seen'],
  ['toAsk', 'jobs.mail_to_ask'],
  ['unverified', 'jobs.mail_unverified'],
  ['misaddressed', 'jobs.mail_misaddressed'],
  ['withheld', 'jobs.mail_withheld'],
  ['noHeaders', 'jobs.mail_no_headers'],
  ['ignored', 'jobs.mail_ignored'],
  ['unreadable', 'jobs.mail_unreadable'],
];

const refusalTexts: Record<string, string> = {
  job_mail_no_account: 'jobs.check_no_account',
  job_mail_account_gone: 'jobs.check_account_gone',
  job_mail_no_address: 'jobs.check_no_address',
};

export function JobMail() {
  useInterfaceLanguage();
  const format = useDateFormat();
  const data = usePageData<JobMailView>(mailPath);
  const [busy, setBusy] = useState(false);
  const [checking, setChecking] = useState(false);
  const [error, setError] = useState('');
  const [refused, setRefused] = useState('');
  const show = (cause: unknown) => {
    const text = cause instanceof ApiError && cause.code ? refusalTexts[cause.code] : undefined;
    if (text) setRefused(text);
    else setError(errorMessage(cause));
  };
  if (data.error)
    return (
      <Notice>
        {uiText('jobs.mail_failed')} {data.error}
      </Notice>
    );
  if (!data.data) return <Loading label={uiText('jobs.mail_loading')} />;
  const view = data.data;
  const choose = async (account: string) => {
    setBusy(true);
    setError('');
    setRefused('');
    try {
      const next = await api<JobMailView>(mailPath, {
        method: 'PUT',
        body: JSON.stringify({ account: account || null, revision: view.revision }),
      });
      data.update(() => next);
    } catch (cause) {
      show(cause);
      void data.refresh();
    } finally {
      setBusy(false);
    }
  };
  const check = async () => {
    setChecking(true);
    setError('');
    setRefused('');
    try {
      const next = await post<JobMailView>(`${mailPath}/check`);
      data.update(() => next);
      refreshJobAccepts();
    } catch (cause) {
      show(cause);
      void data.refresh();
    } finally {
      setChecking(false);
    }
  };
  const run = view.lastRun;
  const counts = run
    ? countLabels.flatMap(([key, text]) =>
        run.counts[key] ? [uiText(text, { count: run.counts[key] })] : [],
      )
    : [];
  return (
    <section className="saved-plan jobs-sources" aria-labelledby="jobs-mail-title">
      <h2 id="jobs-mail-title">{uiText('jobs.job_mail')}</h2>
      <p className="jobs-meta">{uiText('jobs.mail_intro')}</p>
      {view.accounts.length ? (
        <Field label={uiText('jobs.gmail_account')} hint={uiText('jobs.gmail_hint')}>
          <select
            className="input"
            value={view.account?.id ?? ''}
            disabled={busy}
            onChange={(event) => void choose(event.target.value)}
          >
            <option value="">{uiText('jobs.not_chosen')}</option>
            {view.accounts.map((entry) => (
              <option key={entry.id} value={entry.id}>
                {entry.address}
              </option>
            ))}
          </select>
        </Field>
      ) : (
        <p className="muted">{uiText('jobs.connect_gmail')}</p>
      )}
      {view.accountGone && <Notice>{uiText('jobs.account_gone')}</Notice>}
      <p className="jobs-meta">
        {view.schedule
          ? uiText(view.schedule.enabled ? 'jobs.schedule_on' : 'jobs.schedule_paused', {
              title: view.schedule.title,
            })
          : uiText('jobs.no_schedule')}
      </p>
      {view.account && (
        <div className="jobs-actions">
          <Button size="sm" variant="secondary" disabled={checking} onClick={() => void check()}>
            {checking ? uiText('common.checking') : uiText('jobs.check_now')}
          </Button>
        </div>
      )}
      {view.lastFailure && (
        <Notice>
          {uiText('jobs.check_failed', {
            time: formatDateTime(view.lastFailure.at, format),
            reason: view.lastFailure.reason,
          })}
        </Notice>
      )}
      {run ? (
        <>
          <p className="jobs-meta">
            {uiText(view.lastFailure ? 'jobs.last_good_run' : 'jobs.last_run')}{' '}
            {formatDateTime(run.at, format)}:{' '}
            {run.counts.emails
              ? `${uiText('jobs.mail_emails', { count: run.counts.emails })}${counts.length ? `, ${counts.join(', ')}` : ''}.`
              : uiText('jobs.no_new_mail')}
          </p>
          {run.reasons.length > 0 && (
            <ul className="jobs-mail-run">
              {run.reasons.map((reason) => (
                <li key={reason}>{reason}</li>
              ))}
            </ul>
          )}
        </>
      ) : (
        <p className="muted">{uiText('jobs.never_read')}</p>
      )}
      {refused && <Notice>{uiText(refused)}</Notice>}
      {error && !view.lastFailure && <Notice>{error}</Notice>}
      <JobAccepts />
    </section>
  );
}
