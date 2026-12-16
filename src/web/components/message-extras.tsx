import type { PlanItem, Receipt } from '../../shared/contracts';
import { ChevronDown, CircleAlert } from './common-icons';
import { TaskMark } from './task-mark';

const statusWords: Record<PlanItem['status'], string> = {
  open: 'Not started',
  doing: 'In progress',
  done: 'Done',
  blocked: 'Blocked',
};

export function PlanList({ items }: { items: PlanItem[] }) {
  if (!items.length) return null;
  const done = items.filter((item) => item.status === 'done').length;
  return (
    <section className="plan-list" aria-label={`Plan, ${done} of ${items.length} done`}>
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
