import { useEffect, useRef, useState } from 'react';
import type { FeedbackReceipt, StartupFeedbackContext } from '../../src/shared/feedback';
import { feedbackLimits } from '../../src/shared/feedback';
import { Button, Dialog, DialogContent, DialogTitle } from '../../src/web/components/ui';
import { Checkbox } from '../../src/web/components/check-controls';
import './feedback.css';
import { uiText, useInterfaceLanguage } from '../../src/web/lib/chat-language';

export type StartupFeedbackDesktop = {
  openStartupFeedback(): Promise<void>;
  closeStartupFeedback(): Promise<void>;
  startupFeedback(action: string, input?: unknown): Promise<unknown>;
  onStartupFeedback(listener: () => void): (() => void) | undefined;
};

type Review = {
  reviewId: string;
  feedback: string;
  content: string | null;
  recipient: string | null;
};
type Context = StartupFeedbackContext;

export function StartupFeedback({
  desktop,
  onClose,
}: {
  desktop: StartupFeedbackDesktop;
  onClose(): void;
}) {
  useInterfaceLanguage();
  const [context, setContext] = useState<Context>();
  const [feedback, setFeedback] = useState('');
  const [includeReport, setIncludeReport] = useState(true);
  const [review, setReview] = useState<Review>();
  const [receipt, setReceipt] = useState<FeedbackReceipt | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const pending = useRef(false);
  const active = useRef(true);
  const httpStatus = receipt?.httpStatus ? ` (HTTP ${receipt.httpStatus})` : '';

  useEffect(() => {
    void run(loadContext);
    return () => {
      active.current = false;
    };
  }, []);

  async function loadContext() {
    const value = (await desktop.startupFeedback('context')) as Context;
    if (active.current) {
      setContext(value);
      setReceipt(value.pending);
      setReview(undefined);
    }
  }

  async function reconcileAttempt(id: string) {
    const value = (await desktop.startupFeedback('context')) as Context;
    if (!active.current) return false;
    setContext(value);
    if (value.notSentSubmissionId === id) {
      setReceipt(null);
      setReview(undefined);
      return true;
    }
    if (value.pending?.submissionId === id) {
      setReceipt(value.pending);
      return true;
    }
    return false;
  }

  async function run(action: () => Promise<void>) {
    if (pending.current) return;
    pending.current = true;
    setBusy(true);
    setError('');
    try {
      await action();
    } catch (cause) {
      if (active.current)
        setError(cause instanceof Error ? cause.message : uiText('startup.action_failed'));
    } finally {
      pending.current = false;
      if (active.current) setBusy(false);
    }
  }

  const close = () => {
    if (pending.current) return;
    void run(async () => {
      await desktop.closeStartupFeedback();
      onClose();
    });
  };

  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) close();
      }}
    >
      <DialogContent className="startup-feedback" aria-busy={busy}>
        <DialogTitle>{uiText('startup.report_title')}</DialogTitle>
        <p>{uiText('startup.report_lead')}</p>
        {context && (
          <p>
            {uiText('startup.recipient')}{' '}
            <strong>
              {context.recipient === 'n8n'
                ? uiText('startup.team')
                : context.recipient || uiText('startup.reports_off')}
            </strong>
            .
          </p>
        )}
        {context?.recovery && (
          <p role="alert">
            {context.recovery.message}{' '}
            {context.recovery.canPreserve && uiText('startup.recovery_warning')}
          </p>
        )}
        {!receipt && (
          <>
            <label htmlFor="startup-feedback-text">{uiText('startup.what_happened')}</label>
            <textarea
              id="startup-feedback-text"
              rows={4}
              maxLength={feedbackLimits.text}
              value={feedback}
              disabled={busy}
              onChange={(event) => {
                setFeedback(event.target.value);
                setReview(undefined);
              }}
            />
            <label className="startup-feedback-choice">
              <Checkbox
                checked={includeReport}
                disabled={busy}
                onCheckedChange={(checked) => {
                  setIncludeReport(checked);
                  setReview(undefined);
                }}
              />
              {uiText('startup.include_report')}
            </label>
            <p>{uiText('startup.report_contents')}</p>
            {review?.content && (
              <>
                <label htmlFor="startup-feedback-report">{uiText('startup.attachment')}</label>
                <textarea id="startup-feedback-report" rows={12} readOnly value={review.content} />
              </>
            )}
            {review && (
              <p>
                {review.content ? uiText('startup.check_both') : uiText('startup.check_text')}{' '}
                <strong>{uiText('startup.send_report')}</strong>{' '}
                {review.content ? uiText('startup.sends_both') : uiText('startup.sends_text')}
              </p>
            )}
          </>
        )}
        {receipt && (
          <p role="status">
            {receipt.status === 'submitted'
              ? uiText('startup.sent')
              : receipt.status === 'partial'
                ? uiText('startup.sent_without')
                : receipt.status === 'rejected'
                  ? uiText('startup.rejected', {
                      status: httpStatus,
                      reason: receipt.message || uiText('startup.edit_retry'),
                    })
                  : uiText('startup.unknown', { status: httpStatus })}
          </p>
        )}
        {error && <p role="alert">{error}</p>}
        <div className="startup-feedback-actions">
          <Button type="button" variant="outline" disabled={busy} onClick={close}>
            {uiText('common.close')}
          </Button>
          {(!context || context.recovery) && !busy && (
            <Button type="button" onClick={() => void run(loadContext)}>
              {context?.recovery ? uiText('startup.retry_status') : uiText('common.try')}
            </Button>
          )}
          {context?.recovery?.canPreserve && (
            <Button
              type="button"
              disabled={busy || !context.enabled}
              onClick={() =>
                void run(async () => {
                  await desktop.startupFeedback('recover', { confirm: true });
                  await loadContext();
                })
              }
            >
              {uiText('startup.start_new')}
            </Button>
          )}
          {receipt?.status === 'partial' && receipt.canRetryAttachments && (
            <Button
              type="button"
              disabled={busy}
              onClick={() =>
                void run(async () => {
                  const id = receipt.submissionId;
                  setReceipt({ ...receipt, status: 'unknown', canRetryAttachments: false });
                  try {
                    const value = (await desktop.startupFeedback('repair', id)) as FeedbackReceipt;
                    if (active.current) setReceipt(value);
                  } catch (cause) {
                    try {
                      await reconcileAttempt(id);
                    } catch {}
                    throw cause;
                  }
                })
              }
            >
              {uiText('startup.send_again')}
            </Button>
          )}
          {(receipt?.status === 'unknown' || receipt?.status === 'partial') && (
            <Button
              type="button"
              disabled={busy}
              onClick={() =>
                void run(async () => {
                  const id = receipt.submissionId;
                  const value = (await desktop.startupFeedback('status')) as FeedbackReceipt;
                  if (value?.submissionId === id) {
                    if (active.current) setReceipt(value);
                  } else if (!(await reconcileAttempt(id))) {
                    throw new Error(uiText('startup.other_report'));
                  }
                })
              }
            >
              {uiText('common.check_3')}
            </Button>
          )}
          {receipt?.status === 'rejected' && (
            <Button
              type="button"
              disabled={busy}
              onClick={() => {
                setReceipt(null);
                setReview(undefined);
              }}
            >
              {uiText('startup.edit_report')}
            </Button>
          )}
          {(receipt?.status === 'submitted' || receipt?.status === 'partial') && (
            <Button
              type="button"
              disabled={busy}
              onClick={() => {
                setReceipt(null);
                setReview(undefined);
                setFeedback('');
              }}
            >
              {uiText('startup.new_report')}
            </Button>
          )}
          {!receipt && !review && (
            <Button
              type="button"
              disabled={busy || !context?.enabled || Boolean(context.recovery) || !feedback.trim()}
              onClick={() =>
                void run(async () => {
                  const value = (await desktop.startupFeedback('review', {
                    feedback,
                    includeReport,
                  })) as Review;
                  if (active.current) setReview(value);
                })
              }
            >
              {busy ? uiText('common.preparing') : uiText('common.review')}
            </Button>
          )}
          {!receipt && review && (
            <Button
              type="button"
              disabled={busy}
              onClick={() =>
                void run(async () => {
                  const id = review.reviewId;
                  try {
                    const value = (await desktop.startupFeedback('send', id)) as FeedbackReceipt;
                    if (active.current) setReceipt(value);
                  } catch (cause) {
                    if (active.current) setReceipt({ submissionId: id, status: 'unknown' });
                    try {
                      await reconcileAttempt(id);
                    } catch {}
                    throw cause;
                  }
                })
              }
            >
              {busy ? uiText('common.sending') : uiText('startup.send_report')}
            </Button>
          )}
        </div>
      </DialogContent>
    </Dialog>
  );
}
