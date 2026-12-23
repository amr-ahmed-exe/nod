import { useState } from 'react';
import type { JobHelperPairing, JobHelperView } from '../../shared/job-helper';
import { Button, Loading, Notice } from '../components/ui';
import { usePageData } from '../hooks/use-page-data';
import { api, errorMessage, post } from '../lib/api';
import { copyContent } from '../lib/clipboard';
import { formatDateTime, useDateFormat } from '../lib/date-format';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

export const helperPath = '/api/jobs/helper';

type Message = { kind: 'info' | 'success' | 'error'; text: string } | null;

export function Helper() {
  useInterfaceLanguage();
  const format = useDateFormat();
  const data = usePageData<JobHelperView>(helperPath);
  const [code, setCode] = useState<JobHelperPairing | null>(null);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<Message>(null);
  const waiting = code && data.data?.pairing ? code : null;
  const run = async (work: () => Promise<void>) => {
    setBusy(true);
    setMessage(null);
    try {
      await work();
    } catch (cause) {
      setMessage({ kind: 'error', text: errorMessage(cause) });
    } finally {
      setBusy(false);
      void data.refresh();
    }
  };
  const pair = () =>
    run(async () => {
      const next = await post<JobHelperPairing>(`${helperPath}/pairing`);
      setCode(next);
      try {
        await copyContent(next.code);
        setMessage({ kind: 'info', text: uiText('jobs.code_copied') });
      } catch {
        setMessage({ kind: 'info', text: uiText('jobs.run_script') });
      }
    });
  const cancel = () =>
    run(async () => {
      await api(`${helperPath}/pairing`, { method: 'DELETE' });
      setCode(null);
    });
  const revoke = (id: string) =>
    run(async () => {
      await post(`${helperPath}/${id}/revoke`);
      setMessage({ kind: 'success', text: uiText('jobs.unpaired') });
    });
  return (
    <div className="jobs-panel">
      <section className="saved-plan" aria-labelledby="jobs-helper-title">
        <h2 id="jobs-helper-title">{uiText('jobs.browser_helper')}</h2>
        <p className="jobs-meta">{uiText('jobs.helper_intro')}</p>
        <ol className="jobs-steps">
          <li>{uiText('jobs.install_helper')}</li>
          <li>
            {uiText('jobs.select')} <strong>{uiText('jobs.pair_helper')}</strong>{' '}
            {uiText('jobs.copies_code')}
          </li>
          <li>{uiText('jobs.run_pairing')}</li>
        </ol>
        {waiting ? (
          <div className="jobs-pairing">
            <p className="jobs-pairing-code" aria-label={uiText('jobs.pairing_code')}>
              {waiting.code}
            </p>
            <p className="jobs-meta">
              {uiText('jobs.valid_until')}{' '}
              <time dateTime={waiting.expiresAt}>{formatDateTime(waiting.expiresAt, format)}</time>
              {uiText('jobs.once_five')}
            </p>
            <div className="jobs-actions">
              <Button size="sm" variant="ghost" disabled={busy} onClick={() => void cancel()}>
                {uiText('common.cancel')}
              </Button>
            </div>
          </div>
        ) : (
          <div className="jobs-actions">
            <Button size="sm" disabled={busy} onClick={() => void pair()}>
              {uiText('jobs.pair_helper')}
            </Button>
          </div>
        )}
        {message && <Notice kind={message.kind}>{message.text}</Notice>}
      </section>
      <section className="jobs-company-section" aria-labelledby="jobs-helpers-title">
        <h2 id="jobs-helpers-title">{uiText('jobs.paired_helpers')}</h2>
        {data.error ? (
          <Notice>
            {uiText('jobs.paired_failed')} {data.error}
          </Notice>
        ) : !data.data ? (
          <Loading label={uiText('jobs.paired_loading')} />
        ) : data.data.helpers.length ? (
          <div className="saved-plan-list">
            {data.data.helpers.map((helper) => (
              <article key={helper.id} className="saved-plan">
                <div className="saved-plan-title">
                  <h3>{uiText('jobs.browser_helper')}</h3>
                  <span className="jobs-badge" title={uiText('jobs.extension_id')}>
                    {helper.extensionId.slice(0, 8)}
                  </span>
                </div>
                <p className="jobs-meta">
                  {uiText('jobs.paired')}{' '}
                  <time dateTime={helper.pairedAt}>{formatDateTime(helper.pairedAt, format)}</time>{' '}
                  ·{' '}
                  {helper.lastUsedAt ? (
                    <>
                      {uiText('jobs.last_used')}{' '}
                      <time dateTime={helper.lastUsedAt}>
                        {formatDateTime(helper.lastUsedAt, format)}
                      </time>
                    </>
                  ) : (
                    uiText('jobs.not_used')
                  )}
                </p>
                <div className="jobs-actions">
                  <Button
                    size="sm"
                    variant="ghost"
                    disabled={busy}
                    onClick={() => void revoke(helper.id)}
                  >
                    {uiText('jobs.revoke')}
                  </Button>
                </div>
              </article>
            ))}
          </div>
        ) : (
          <p className="muted">{uiText('jobs.none_paired')}</p>
        )}
      </section>
    </div>
  );
}
