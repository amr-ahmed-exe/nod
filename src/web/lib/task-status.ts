import { uiText } from './chat-language';
import type { Task, TaskStatus } from '../../shared/contracts';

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

export function taskHeadline(task: Task) {
  if (task.status === 'done' || task.status === 'cancelled') return task.result || task.now;
  if (task.status === 'needs_you') return task.question ?? uiText('work.reply_to_3');
  if (task.status === 'failed') return uiText('work.failed');
  return task.now;
}
