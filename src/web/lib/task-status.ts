import { uiText } from './chat-language';
import type { Task, TaskCancelReason, TaskStatus } from '../../shared/contracts';

export const taskLabels: Record<TaskStatus, string> = {
  get queued() {
    return uiText('work.status_3');
  },
  get failed() {
    return uiText('work.status_4');
  },
  get working() {
    return uiText('work.status_5');
  },
  get needs_you() {
    return uiText('work.status_6');
  },
  get waiting() {
    return uiText('work.status_7');
  },
  get scheduled() {
    return uiText('work.status');
  },
  get done() {
    return uiText('work.status_8');
  },
  get cancelled() {
    return uiText('work.status_2');
  },
};

export const taskCancelReasons: Record<TaskCancelReason, string> = {
  get owner_stopped() {
    return uiText('work.cancel_owner_stopped');
  },
  get nod_stopped() {
    return uiText('work.cancel_nod_stopped');
  },
  get bot_removed() {
    return uiText('work.cancel_bot_removed');
  },
};

export function taskHeadline(task: Task) {
  if (task.status === 'done') return task.result || task.now;
  if (task.status === 'cancelled')
    return task.result || (task.cancelReason ? taskCancelReasons[task.cancelReason] : task.now);
  if (task.status === 'needs_you') return task.question ?? uiText('work.reply_3');
  if (task.status === 'failed') return uiText('work.failed');
  return task.now;
}
