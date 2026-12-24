import { laterStatuses, type JobPerson, type JobPersonStatus } from '../../shared/job-companies';
import { Button } from '../components/ui';
import { currentInterfaceLanguage, uiText, useInterfaceLanguage } from '../lib/chat-language';

type Label = (status: JobPersonStatus) => string;

const listed = (items: string[]) =>
  new Intl.ListFormat(currentInterfaceLanguage(), { type: 'conjunction' }).format(items);

const quoted = (status: string) => uiText('jobs.quoted_status', { status });

export function clearedBy(person: JobPerson, status: JobPersonStatus, label: Label) {
  const later = laterStatuses(status);
  if (!later.includes(person.status)) return [];
  const dates = later.filter((name) => person.times[name]).map((name) => quoted(label(name)));
  const draft = person.draftInfo;
  const own = draft?.state === 'edited' && draft.editedBy !== 'nod';
  const followedUp = person.followUp?.state === 'done' || person.followUp?.state === 'dismissed';
  return [
    ...(dates.length
      ? [uiText('jobs.back_dates', { count: dates.length, names: listed(dates) })]
      : []),
    ...(later.includes('asked') && followedUp ? [uiText('jobs.back_follow_up')] : []),
    ...(status === 'invited' && person.draft && !own ? [uiText('jobs.back_message')] : []),
  ];
}

export function StatusBack({
  person,
  back,
  label,
  busy,
  onConfirm,
  onKeep,
}: {
  person: JobPerson;
  back: JobPersonStatus;
  label: Label;
  busy: boolean;
  onConfirm(): void;
  onKeep(): void;
}) {
  useInterfaceLanguage();
  return (
    <div className="jobs-actions jobs-status-back" role="alert">
      <span className="jobs-meta">
        {uiText('jobs.going_back', {
          status: label(back),
          items: listed(clearedBy(person, back, label)),
        })}
      </span>
      <Button size="sm" variant="destructive" disabled={busy} onClick={onConfirm}>
        {uiText('jobs.go_back_to', { status: label(back) })}
      </Button>
      <Button size="sm" variant="ghost" disabled={busy} onClick={onKeep}>
        {uiText('jobs.keep_status', { status: label(person.status) })}
      </Button>
    </div>
  );
}
