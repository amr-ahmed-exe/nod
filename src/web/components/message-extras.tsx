import { useEffect, useState } from 'react';
import type { PlanItem, Receipt } from '../../shared/contracts';
import type { ModelNote } from '../../shared/model-health';
import { chatText, useChatLanguage, uiText, useInterfaceLanguage } from '../lib/chat-language';
import { PLAN_FOLD_MS, PLAN_LINGER_MS, nextLivePlan, planProgress } from '../lib/chat-messages';
import { prefersReducedMotion } from './motion';
import { ChevronDown, CircleAlert } from './common-icons';
import { TaskMark } from './task-mark';

export function ModelNoteLine({ note }: { note: ModelNote }) {
  return (
    <p className="model-note" data-kind={note.kind} dir="auto">
      {note.line}
    </p>
  );
}

export function PlanList({ items, live }: { items: PlanItem[]; live?: boolean }) {
  const language = useChatLanguage();
  if (!items.length) return null;
  const done = items.filter((item) => item.status === 'done').length;
  const current = items.find((item) => item.status === 'doing');
  const summary =
    chatText(language, 'plan.summary', { done, total: items.length }) +
    (current ? chatText(language, 'plan.now', { current: current.text }) : '');
  return (
    <section
      className="plan-list"
      dir="auto"
      aria-label={chatText(language, 'plan.label', { done, total: items.length })}
    >
      {live && (
        <p className="sr-only" role="status" aria-live="polite" dir="auto">
          {summary}
        </p>
      )}
      <ol>
        {items.map((item, index) => (
          <li key={index} data-status={item.status}>
            {item.status === 'open' ? (
              <svg
                className="task-mark"
                viewBox="0 0 32 32"
                width={18}
                height={18}
                aria-hidden="true"
              >
                <circle className="task-mark-ring task-mark-open" cx="16" cy="16" r="10" />
              </svg>
            ) : (
              <TaskMark
                size={18}
                status={
                  item.status === 'done'
                    ? 'done'
                    : item.status === 'blocked'
                      ? 'needs_you'
                      : 'working'
                }
              />
            )}
            <span dir="auto">{item.text}</span>
            <span className="sr-only">{chatText(language, `plan.${item.status}`)}</span>
          </li>
        ))}
      </ol>
    </section>
  );
}

export function LivePlanBlock({
  current,
  waiting,
}: {
  current: PlanItem[] | undefined;
  waiting: boolean;
}) {
  const [kept, setKept] = useState<PlanItem[] | null>(null);
  const [folding, setFolding] = useState(false);
  useEffect(() => {
    if (!current?.length) return;
    setKept(current);
    setFolding(false);
  }, [current]);
  const live = nextLivePlan(kept, current, waiting);
  const ending = live?.ending ?? false;
  useEffect(() => {
    if (!ending) {
      setFolding(false);
      return;
    }
    const timer = setTimeout(() => {
      if (prefersReducedMotion()) setKept(null);
      else setFolding(true);
    }, PLAN_LINGER_MS);
    return () => clearTimeout(timer);
  }, [ending]);
  useEffect(() => {
    if (!folding) return;
    const timer = setTimeout(() => {
      setKept(null);
      setFolding(false);
    }, PLAN_FOLD_MS);
    return () => clearTimeout(timer);
  }, [folding]);
  if (!live) return null;
  return (
    <div className="plan-live" data-folding={folding || undefined}>
      <div>
        <PlanList items={live.items} live={!ending} />
      </div>
    </div>
  );
}

export function ReceiptLine({ receipt, plan }: { receipt?: Receipt; plan?: PlanItem[] }) {
  useInterfaceLanguage();
  const language = useChatLanguage();
  const progress = planProgress(plan);
  const line = [
    receipt?.line,
    progress && (!progress.complete || !receipt?.line)
      ? chatText(language, 'plan.summary', { done: progress.done, total: progress.total })
      : '',
  ]
    .filter(Boolean)
    .join(' · ');
  if (!line) return null;
  const failed = receipt?.failed ?? 0;
  const items = receipt?.items.filter((item) => item.text !== receipt.line) ?? [];
  return (
    <details className="receipt" dir="auto" data-failed={failed > 0 || undefined}>
      <summary>
        {failed > 0 && <CircleAlert size={14} aria-hidden="true" />}
        <span dir="auto">{line}</span>
        <ChevronDown size={14} aria-hidden="true" />
      </summary>
      {plan?.length ? (
        <ul
          aria-label={chatText(language, 'plan.label', {
            done: progress!.done,
            total: progress!.total,
          })}
        >
          {plan.map((item, index) => (
            <li key={index} data-state={item.status === 'done' ? 'done' : 'open'}>
              <span dir="auto">{item.text}</span>
              <span className="sr-only">{chatText(language, `plan.${item.status}`)}</span>
            </li>
          ))}
        </ul>
      ) : null}
      {items.length ? (
        <ul aria-label={uiText('chat.what_nod_did')}>
          {items.map((item, index) => (
            <li key={index} data-state={item.state}>
              <span dir="auto">{item.text}</span>
            </li>
          ))}
        </ul>
      ) : null}
    </details>
  );
}
