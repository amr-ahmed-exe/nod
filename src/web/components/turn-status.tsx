import { CircleCheck, CircleDashed, LoaderCircle, MessageCircle, CircleAlert } from './icons';
import type { TurnStatus } from '../../shared/contracts';
import { uiText } from '../lib/chat-language';

export const statusLabels: Record<TurnStatus, string> = {
  get queued() {
    return uiText('common.queued');
  },
  get running() {
    return uiText('common.working');
  },
  get waiting() {
    return uiText('work.needs_your_input');
  },
  get succeeded() {
    return uiText('common.done');
  },
  get failed() {
    return uiText('work.could_not_finish');
  },
  get cancelled() {
    return uiText('common.stopped');
  },
};

export function StatusIcon({ status }: { status: TurnStatus }) {
  if (status === 'running') return <LoaderCircle size={16} className="spin" aria-hidden="true" />;
  if (status === 'waiting') return <MessageCircle size={16} aria-hidden="true" />;
  if (status === 'succeeded') return <CircleCheck size={16} aria-hidden="true" />;
  if (status === 'failed') return <CircleAlert size={16} aria-hidden="true" />;
  return <CircleDashed size={16} aria-hidden="true" />;
}
