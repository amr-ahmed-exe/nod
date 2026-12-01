import { useEffect, useState } from 'react';
import type { ApprovalView, ApprovalsResponse } from '../../shared/contracts';
import { usePageData } from '../hooks/use-page-data';
import { api, errorMessage } from '../lib/api';
import { Button, Notice } from './ui';
import { CircleAlert } from './icons';
import './approvals.css';

export function PendingApprovals({
  threadId,
  visible = true,
  refresh,
}: {
  threadId: string;
  visible?: boolean;
  refresh(): Promise<void>;
}) {
  const {
    data,
    error,
    refresh: reload,
  } = usePageData<ApprovalsResponse>(`/api/approvals?threadId=${encodeURIComponent(threadId)}`);
  const [busy, setBusy] = useState('');
  const [notice, setNotice] = useState('');
  const [failure, setFailure] = useState('');
  const pending = (data?.approvals ?? []).filter((approval) => approval.status === 'pending');

  useEffect(() => {
    if (!visible) return;
    const timer = setInterval(() => void reload(), 2500);
    return () => clearInterval(timer);
  }, [visible, reload]);

  if (!visible) return null;

  async function decide(id: string, decision: 'allow' | 'deny') {
    setBusy(id);
    setFailure('');
    setNotice('');
    try {
      const saved = await api<ApprovalView>(`/api/approvals/${encodeURIComponent(id)}/decision`, {
        method: 'POST',
        body: JSON.stringify({ decision }),
      });
      const result = (saved.result ?? null) as {
        deleted?: string;
        moved?: string;
        saved?: string;
        source?: string;
        trashed?: string;
        written?: string;
        created?: string;
        replaced?: boolean;
        error?: string;
      } | null;
      if (saved.status === 'done') {
        setNotice(
          result?.deleted
            ? `Deleted "${result.deleted}".`
            : result?.moved
              ? `Moved "${result.moved}".`
              : result?.saved
                ? result.source && result.source !== result.saved
                  ? `Saved "${result.source}" as "${result.saved}".`
                  : `Saved "${result.saved}".`
                : result?.written
                  ? `Wrote "${result.written}".${result.replaced ? ' The previous version is in Trash.' : ''}`
                  : result?.created
                    ? `Created "${result.created}".`
                    : result?.trashed
                      ? `Moved "${result.trashed}" to Trash.`
                      : 'Done.',
        );
      } else if (saved.status === 'denied') {
        setNotice('Denied. Nothing changed.');
      } else {
        setNotice(
          result?.error
            ? `${result.error} Nothing was retried.`
            : 'That action could not be completed. Nothing was retried.',
        );
      }
      await Promise.all([refresh(), reload()]);
    } catch (cause) {
      setFailure(errorMessage(cause));
      await reload();
    } finally {
      setBusy('');
    }
  }

  if (!pending.length && !notice && !failure) return null;

  return (
    <section className="approvals" aria-label="Waiting for your approval">
      {pending.length > 0 && (
        <>
          <header className="approvals-head">
            <CircleAlert size={16} aria-hidden="true" />
            <span>Waiting for your approval</span>
          </header>
          {pending.map((approval) => (
            <article className="approval-card" key={approval.id}>
              <div className="approval-card-head">
                <strong>{approval.title}</strong>
                <span>Once</span>
              </div>
              <p>{approval.summary}</p>
              {!!approval.preview && <pre className="approval-preview">{approval.preview}</pre>}
              {approval.previewCut && (
                <p className="approval-preview-cut">
                  The preview is cut. Ask Nod with a smaller change to see all of it.
                </p>
              )}
              <div className="approval-actions">
                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  disabled={busy === approval.id}
                  onClick={() => void decide(approval.id, 'deny')}
                >
                  Deny
                </Button>
                <Button
                  type="button"
                  size="sm"
                  disabled={busy === approval.id}
                  onClick={() => void decide(approval.id, 'allow')}
                >
                  Allow once
                </Button>
              </div>
            </article>
          ))}
        </>
      )}
      {notice && (
        <Notice kind="success" onDismiss={() => setNotice('')}>
          {notice}
        </Notice>
      )}
      {failure && <Notice onDismiss={() => setFailure('')}>{failure}</Notice>}
      {error && <Notice>{error}</Notice>}
    </section>
  );
}
