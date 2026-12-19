import type { PlanItem, Receipt } from '../../shared/contracts';
import type { ModelNote } from '../../shared/model-health';
import { ChevronDown, CircleAlert } from './common-icons';
import { TaskMark } from './task-mark';

const statusWords: Record<PlanItem['status'], string> = {
  open: 'Not started',
  doing: 'In progress',
  done: 'Done',
  blocked: 'Blocked',
};

export function ModelNoteLine({ note }: { note: ModelNote }) {
  return (
    <p className="model-note" data-kind={note.kind} dir="auto">
      {note.line}
    </p>
  );
}

export function PlanList({ items, live }: { items: PlanItem[]; live?: boolean }) {
  if (!items.length) return null;
  const done = items.filter((item) => item.status === 'done').length;
  const current = items.find((item) => item.status === 'doing');
  const summary = `${done} of ${items.length} steps done${current ? `. Now: ${current.text}` : ''}`;
  return (
    <section className="plan-list" aria-label={`Plan, ${done} of ${items.length} done`}>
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
            <span className="sr-only">{statusWords[item.status]}</span>
          </li>
        ))}
      </ol>
    </section>
  );
}

export function ReceiptLine({ receipt }: { receipt: Receipt }) {
  if (!receipt.line) return null;
  return (
    <details className="receipt" data-failed={receipt.failed > 0 || undefined}>
      <summary>
        {receipt.failed > 0 && <CircleAlert size={14} aria-hidden="true" />}
        <span dir="auto">{receipt.line}</span>
        <ChevronDown size={14} aria-hidden="true" />
      </summary>
      <ul aria-label="What Nod did">
        {receipt.items.map((item, index) => (
          <li key={index} data-state={item.state}>
            <span dir="auto">{item.text}</span>
          </li>
        ))}
      </ul>
    </details>
  );
}
