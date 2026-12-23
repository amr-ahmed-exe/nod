import { useContext } from 'react';
import { ChatBot, ChatBots, focusMessage } from '../lib/bots';
import { BotAvatar } from './bot-avatar';
import { ArrowDown } from 'lucide-react';
import { parseClayAvatar } from '../../shared/clay-avatar';
import type { Task } from '../../shared/contracts';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

const started = (task: Task) => task.status === 'queued' || task.status === 'working';

export function TaskChip({
  task,
  running,
  answerId,
}: {
  task: Task;
  running: boolean;
  answerId?: string;
}) {
  useInterfaceLanguage();
  const botId = useContext(ChatBot);
  const assigned = useContext(ChatBots).find((b) => b.id === task.botId);
  const delegated = !botId && task.delegation;
  const tone = delegated && assigned ? parseClayAvatar(assigned.avatar)?.color : undefined;
  const inStack =
    started(task) || task.status === 'needs_you' || task.status === 'failed' || running;
  const doneTarget = (delegated && delegated.resultId) || task.finishMessageId || answerId;
  const state =
    task.status === 'needs_you'
      ? 'needs_you'
      : task.status === 'failed'
        ? 'failed'
        : inStack
          ? 'working'
          : task.status === 'done'
            ? 'done'
            : 'idle';
  const kicker =
    task.status === 'needs_you'
      ? uiText('common.needs_you')
      : task.status === 'failed'
        ? uiText('common.task_failed')
        : inStack
          ? started(task)
            ? uiText('common.task_running')
            : uiText('common.finishing')
          : task.status === 'done'
            ? uiText('common.task_done')
            : task.status === 'cancelled'
              ? uiText('common.task_stopped')
              : uiText('common.task_waiting');
  const action =
    delegated && task.status !== 'done'
      ? task.status === 'needs_you'
        ? task.browserHandoff
          ? uiText('common.open')
          : uiText('common.reply')
        : uiText('common.details_2')
      : inStack
        ? task.status === 'needs_you'
          ? uiText('common.reply')
          : uiText('common.show_2')
        : task.status === 'done' && doneTarget
          ? uiText('common.see_answer')
          : null;
  const link = (taskId: string | null) =>
    window.dispatchEvent(new CustomEvent('nod:hover-task', { detail: { taskId } }));
  const content = (
    <>
      {delegated && assigned && (
        <BotAvatar name={assigned.name} avatar={assigned.avatar} size="sm" paused />
      )}
      {delegated && <span className="task-chip-assignee">{delegated.name}</span>}
      <span className="task-chip-kicker">{kicker}</span>
      <span className="task-chip-title">
        {delegated && started(task) && task.now && task.now !== task.title
          ? `${task.title} · ${task.now}`
          : task.title}
      </span>
      {action && (
        <span className="task-chip-action">
          {action}
          <ArrowDown size={14} aria-hidden="true" />
        </span>
      )}
    </>
  );
  if (botId && task.delegation)
    return (
      <button
        className="task-chip"
        type="button"
        onClick={() => focusMessage(task.delegation!.messageId)}
      >
        {uiText('work.from_nod_show_request')}
      </button>
    );
  const chip = {
    className: tone ? 'task-chip bot-tone' : 'task-chip',
    'data-tone': tone,
    'data-status': state,
  };
  if (!action) return <div {...chip}>{content}</div>;
  return (
    <button
      type="button"
      {...chip}
      aria-label={`${action}: ${delegated ? `${delegated.name} · ` : ''}${task.title}`}
      onPointerEnter={() => inStack && link(task.id)}
      onPointerLeave={() => link(null)}
      onFocus={() => inStack && link(task.id)}
      onBlur={() => link(null)}
      onClick={() => {
        link(null);
        if (delegated && assigned && task.status === 'needs_you' && task.questionMessageId) {
          if (task.browserHandoff) return focusMessage(task.questionMessageId, assigned.id);
          const opened = !window.dispatchEvent(
            new CustomEvent('nod:open-task', { detail: { taskId: task.id }, cancelable: true }),
          );
          if (!opened) focusMessage(task.questionMessageId, assigned.id);
          return;
        }
        if (inStack || (delegated && task.status !== 'done')) {
          window.dispatchEvent(
            new CustomEvent('nod:open-task', { detail: { taskId: task.id }, cancelable: true }),
          );
          return;
        }
        if (doneTarget)
          focusMessage(doneTarget, delegated && !delegated.resultId ? assigned?.id : botId);
      }}
    >
      {content}
    </button>
  );
}
