import { uiText } from './chat-language';
import type { Task, TaskStatus } from '../../shared/contracts';

export const taskLabels: Record<TaskStatus, string> = {
  get queued() {
    return uiText('work.status_queued');
  },
  get failed() {
    return uiText('work.status_failed');
  },
  get working() {
    return uiText('work.status_working');
  },
  get needs_you() {
    return uiText('work.status_needs_you');
  },
  get waiting() {
    return uiText('work.status_waiting');
  },
  get scheduled() {
    return uiText('work.status_scheduled');
  },
  get done() {
    return uiText('work.status_done');
  },
  get cancelled() {
    return uiText('work.status_cancelled');
  },
};

export function taskHeadline(task: Task) {
  if (task.status === 'done' || task.status === 'cancelled') return task.result || task.now;
  if (task.status === 'needs_you') return task.question ?? uiText('work.reply_to_continue');
  if (task.status === 'failed') return uiText('work.failed_reply');
  return task.now;
}
