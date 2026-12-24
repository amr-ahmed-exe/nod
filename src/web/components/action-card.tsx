import { Fragment, useEffect, useId, useRef, useState, type ReactNode } from 'react';
import type { ApprovalState, MessageApproval } from '../../shared/contracts';
import { errorMessage } from '../lib/api';
import { chatText, useChatLanguage, type ChatLanguage } from '../lib/chat-language';
import { ChoiceBadge, ChoiceCopy } from './choice';
import { AlertCircle, ArrowDown, Check, LoaderCircle, X } from './common-icons';
import { ServiceLogo } from './service-logo';
import { Button } from './ui';

export function ActionCard({
  label,
  title,
  logo,
  settled = false,
  footer,
  children,
}: {
  label: string;
  title?: ReactNode;
  logo?: ReactNode;
  settled?: boolean;
  footer?: ReactNode;
  children: ReactNode;
}) {
  const direction = useChatLanguage() === 'ar' ? 'rtl' : 'auto';
  return (
    <section
      dir={direction}
      className={`action-card${settled ? ' action-card-settled' : ''}`}
      aria-label={label}
      data-analytics-private
    >
      {title && (
        <>
          <header className="action-card-header">
            {logo}
            <h3 className="action-card-title" dir="auto">
              {title}
            </h3>
          </header>
          <div className="action-card-divider" aria-hidden="true" />
        </>
      )}
      <div className="action-card-body">{children}</div>
      {footer}
    </section>
  );
}

export function ApprovalFields({
  fields,
  body,
  bodyCut = false,
}: {
  fields: Array<{ label: string; value: string; more?: true }>;
  body?: string;
  bodyCut?: boolean;
}) {
  const language = useChatLanguage();
  const shown = fields.filter((field) => !field.more);
  const more = fields.filter((field) => field.more);
  const list = (items: typeof fields, className: string) => (
    <dl className={className}>
      {items.map((field) => (
        <Fragment key={field.label}>
          <dt>{field.label}</dt>
          <dd dir="auto">{field.value}</dd>
        </Fragment>
      ))}
    </dl>
  );
  return (
    <>
      {shown.length > 0 && list(shown, 'action-card-fields')}
      {more.length > 0 && (
        <details className="action-card-more">
          <summary>{chatText(language, 'card.details')}</summary>
          {list(more, 'action-card-fields')}
        </details>
      )}
      {body && (
        <div className="action-card-content" dir="auto">
          {body}
        </div>
      )}
      {bodyCut && <p className="action-card-cut">{chatText(language, 'card.cut')}</p>}
    </>
  );
}

type Answer = (approved: boolean, label: string) => Promise<boolean | 'unavailable'>;

function useApproval(approval: MessageApproval, disabled: boolean, onAnswer?: Answer) {
  const language = useChatLanguage();
  const [answered, setAnswered] = useState<ApprovalState | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);
  useEffect(() => {
    if (approval.state === 'pending') return;
    setAnswered(null);
    setError('');
  }, [approval.state]);
  async function answer(approved: boolean, label: string) {
    if (!onAnswer || busy || disabled) return;
    setBusy(true);
    setError('');
    const focused = document.activeElement;
    const message = focused?.closest<HTMLElement>('[data-message-id]');
    try {
      const sent = await onAnswer(approved, label);
      if (
        sent === true &&
        message?.isConnected &&
        (document.activeElement === focused ||
          (document.activeElement === document.body && !focused?.isConnected))
      )
        message.focus({ preventScroll: true });
      if (!mounted.current) return;
      if (sent === 'unavailable') setError(chatText(language, 'card.gone'));
      else if (sent) setAnswered(approved ? 'working' : 'declined');
      else setError(chatText(language, 'card.answer_failed'));
    } catch (cause) {
      if (mounted.current) setError(errorMessage(cause));
    } finally {
      if (mounted.current) setBusy(false);
    }
  }
  return {
    state: approval.state === 'pending' && answered ? answered : approval.state,
    locked: busy || disabled || !onAnswer,
    error,
    answer,
  };
}

function ApprovalStatus({
  state,
  sends = false,
  notRun = false,
}: {
  state: ApprovalState;
  sends?: boolean;
  notRun?: boolean;
}) {
  const language = useChatLanguage();
  return (
    <span className="action-card-status" data-state={state} role="status">
      {state === 'working' && <LoaderCircle size={16} className="spin" aria-hidden="true" />}
      {state === 'done' && <Check size={16} aria-hidden="true" />}
      {state === 'declined' && <X size={16} aria-hidden="true" />}
      {chatText(
        language,
        state === 'working'
          ? sends
            ? 'card.sending'
            : 'card.working'
          : state === 'done'
            ? sends
              ? 'card.sent'
              : 'card.done'
            : state === 'declined'
              ? 'card.cancelled'
              : notRun
                ? 'card.not_run'
                : 'card.expired',
      )}
    </span>
  );
}

function UncertainNote({ app }: { app: string }) {
  const language = useChatLanguage();
  const named = app || chatText(language, 'card.the_app');
  return (
    <div className="action-card-note" role="status">
      <p className="action-card-note-title">
        <AlertCircle size={16} aria-hidden="true" />
        {chatText(language, 'card.may_have_run')}
      </p>
      <p dir="auto">{chatText(language, 'card.no_confirm', { app: named })}</p>
    </div>
  );
}

interface ApprovalProps {
  approval: MessageApproval;
  disabled?: boolean;
  onAnswer?: Answer;
  onStopTask?(): Promise<void>;
  taskStopped?: boolean;
  children: ReactNode;
}

function declineLabel(approval: MessageApproval, language: ChatLanguage) {
  return (
    approval.decline ??
    chatText(language, /^cancel\b/i.test(approval.title) ? 'card.no' : 'card.cancel')
  );
}

function ApprovalReason({ approval }: { approval: MessageApproval }) {
  if (!approval.why) return null;
  return <p className="approval-reason">{approval.why}</p>;
}

export function ApprovalChoiceCard({
  approval,
  disabled = false,
  onAnswer,
  onStopTask,
  taskStopped = false,
  children,
}: ApprovalProps) {
  const id = useId();
  const language = useChatLanguage();
  const { state, locked, error, answer } = useApproval(approval, disabled, onAnswer);
  const [stopping, setStopping] = useState(false);
  const [stopped, setStopped] = useState(false);
  const [stopError, setStopError] = useState('');
  const task = Boolean(onStopTask);
  const rows = task
    ? [approval.title, chatText(language, 'card.skip'), chatText(language, 'card.stop_task')]
    : [approval.approve ?? approval.title, declineLabel(approval, language)];
  const ended =
    task &&
    (stopped || taskStopped) &&
    (state === 'pending' || (state === 'expired' && !approval.failure));
  const chosen = ended ? 2 : state === 'declined' ? 1 : 0;
  const stop = async () => {
    if (!onStopTask || stopping || locked) return;
    setStopping(true);
    setStopError('');
    try {
      await onStopTask();
      setStopped(true);
    } catch (cause) {
      setStopError(errorMessage(cause));
    } finally {
      setStopping(false);
    }
  };
  return (
    <section
      dir="auto"
      className={`action-card choice-card${state === 'pending' && !ended ? '' : ' action-card-settled'}`}
      aria-labelledby={`${id}-question`}
      data-analytics-private
    >
      <div className="choice-card-heading">
        <div id={`${id}-question`} className="choice-card-title">
          {children}
        </div>
        <ApprovalReason approval={approval} />
      </div>
      {state === 'pending' && !ended ? (
        <div className="choice-card-list" role="group" aria-labelledby={`${id}-question`}>
          {rows.map((label, index) => (
            <button
              key={label}
              type="button"
              className="choice-card-row"
              aria-disabled={locked || stopping}
              onClick={() => {
                if (stopping) return;
                setStopError('');
                if (index === 2) void stop();
                else void answer(index === 0, label);
              }}
            >
              <ChoiceBadge index={index} />
              <ChoiceCopy
                label={stopping && index === 2 ? chatText(language, 'card.stopping') : label}
              />
            </button>
          ))}
        </div>
      ) : (
        <div
          className="choice-card-list"
          role="group"
          aria-label={chatText(language, 'card.your_answer')}
        >
          <div className="choice-card-row choice-card-chosen">
            {(ended || state !== 'expired') && <ChoiceBadge index={chosen} on />}
            <ChoiceCopy
              label={
                ended
                  ? chatText(language, 'card.task_stopped')
                  : state === 'expired'
                    ? approval.failure
                      ? chatText(language, 'card.not_run')
                      : chatText(language, 'card.expired')
                    : rows[chosen]!
              }
            />
            {(state === 'working' || state === 'done') && <ApprovalStatus state={state} />}
          </div>
        </div>
      )}
      {stopError && (
        <div className="choice-card-footer">
          <p className="choice-card-error" role="alert">
            {stopError}
          </p>
        </div>
      )}
      {state === 'uncertain' && <UncertainNote app={approval.app} />}
      {approval.failure && (
        <div className="choice-card-footer">
          <p className="choice-card-error" role="alert">
            {approval.failure}
          </p>
        </div>
      )}
      {error && (
        <div className="choice-card-footer">
          <p className="choice-card-error" role="alert">
            {error}
          </p>
        </div>
      )}
    </section>
  );
}

export function ApprovalCard({ approval, disabled = false, onAnswer, children }: ApprovalProps) {
  const { state, locked, error, answer } = useApproval(approval, disabled, onAnswer);
  const language = useChatLanguage();
  const action = approval.title.trim() || chatText(language, 'card.approve');
  const allow = approval.approve ?? action;
  const refusal = declineLabel(approval, language);
  return (
    <ActionCard
      label={approval.app ? `${approval.app}: ${approval.title}` : approval.title}
      title={approval.title}
      logo={approval.slug ? <ServiceLogo slug={approval.slug} size={20} /> : undefined}
      settled={state !== 'pending'}
      footer={
        state === 'pending' ? (
          <div className="action-card-actions">
            {error && (
              <p className="action-card-error" role="alert">
                {error}
              </p>
            )}
            <Button
              type="button"
              variant="ghost"
              aria-disabled={locked}
              onClick={() => void answer(false, refusal)}
            >
              {refusal}
            </Button>
            <Button
              type="button"
              variant={/^(delete|remove|trash)\b/i.test(action) ? 'destructive' : 'default'}
              aria-disabled={locked}
              onClick={() => void answer(true, allow)}
            >
              {allow}
            </Button>
          </div>
        ) : state === 'uncertain' ? (
          <UncertainNote app={approval.app} />
        ) : (
          <div className="action-card-footer">
            <ApprovalStatus
              state={state}
              sends={/^Send\b/.test(action)}
              notRun={Boolean(approval.failure)}
            />
          </div>
        )
      }
    >
      {children}
      <ApprovalReason approval={approval} />
      {approval.failure && (
        <p className="action-card-error" role="alert">
          {approval.failure}
        </p>
      )}
    </ActionCard>
  );
}

export function CodeRequestCard() {
  const language = useChatLanguage();
  return (
    <ActionCard
      label={chatText(language, 'card.code_waiting')}
      title={chatText(language, 'card.code_title')}
    >
      <div className="code-card-slots" aria-hidden="true">
        {Array.from({ length: 3 }, (_, index) => (
          <span key={index} />
        ))}
      </div>
      <p className="code-card-hint">
        <ArrowDown size={16} aria-hidden="true" />
        {chatText(language, 'card.code_hint')}
      </p>
    </ActionCard>
  );
}
