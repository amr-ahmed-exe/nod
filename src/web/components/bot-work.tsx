import { useContext, type ReactNode } from 'react';
import { ChatBots } from '../lib/bots';
import { BotAvatar } from './bot-avatar';
import Markdown from 'react-markdown';
import type { Schedule, Task } from '../../shared/contracts';
import { taskHeadline, taskLabels } from '../lib/task-status';
import { usePageData } from '../hooks/use-page-data';
import { useDateFormat } from '../lib/date-format';
import { newPlanPrompt, scheduleDate, scheduleLabel } from '../lib/schedules';
import { schedulesPath } from '../lib/schedule-reconciliation';
import { CalendarClock, Check, ChevronRight, ListChecks } from './common-icons';
import { Loading, Notice } from './ui';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

export type WorkView =
  | { kind: 'tasks' }
  | { kind: 'task'; id: string; back?: WorkView }
  | { kind: 'schedules' }
  | { kind: 'schedule'; id: string; back?: WorkView };

const closed = (task: Task) => task.status === 'done' || task.status === 'cancelled';
const rank = (task: Task) =>
  task.status === 'needs_you'
    ? 0
    : task.status === 'failed'
      ? 1
      : task.status === 'working'
        ? 2
        : 3;
const shown = 3;

function today(value: string | null) {
  if (!value) return false;
  const day = new Date(value);
  const now = new Date();
  return day.toDateString() === now.toDateString();
}

export function sortWork(tasks: Task[], botId?: string) {
  const own = tasks.filter((task) =>
    botId ? task.botId === botId : !task.botId || task.delegation,
  );
  const open = own
    .filter((task) => !closed(task))
    .sort((a, b) => rank(a) - rank(b) || b.createdAt.localeCompare(a.createdAt));
  const done = own
    .filter(closed)
    .sort((a, b) => (b.closedAt ?? '').localeCompare(a.closedAt ?? ''));
  return { open, done, doneToday: done.filter((task) => today(task.closedAt)) };
}

export function sortSchedules(schedules: Schedule[], botId?: string) {
  const own = schedules.filter((item) => (botId ? item.botId === botId : !item.botId));
  const upcoming = own
    .filter((item) => item.enabled && item.nextRun)
    .sort((a, b) => a.nextRun!.localeCompare(b.nextRun!) || a.id.localeCompare(b.id));
  return { upcoming, inactive: own.filter((item) => !upcoming.includes(item)) };
}

export function StatusPill({ task }: { task: Task }) {
  return (
    <span className="work-pill" data-status={task.status}>
      {taskLabels[task.status]}
    </span>
  );
}

export function WorkRow({
  assignedId,
  title,
  line,
  end,
  onOpen,
}: {
  assignedId?: string | null;
  title: string;
  line: string;
  end?: ReactNode;
  onOpen(): void;
}) {
  const assigned = useContext(ChatBots).find((b) => b.id === assignedId);
  return (
    <button type="button" className="work-row" onClick={onOpen}>
      {assigned && <BotAvatar name={assigned.name} avatar={assigned.avatar} size="sm" paused />}
      <span className="work-row-text">
        <span className="work-row-title">{title}</span>
        {line && (
          <span className="work-row-line">
            <Markdown allowedElements={[]} unwrapDisallowed>
              {line}
            </Markdown>
          </span>
        )}
      </span>
      {end}
      <ChevronRight size={14} aria-hidden="true" className="work-row-chevron" />
    </button>
  );
}

export function scheduleWhen(schedule: Schedule, dateFormat: ReturnType<typeof useDateFormat>) {
  const timing = scheduleTiming(schedule, dateFormat);
  return schedule.enabled && schedule.nextRun
    ? uiText('work.next', {
        timing,
        date: scheduleDate(schedule.nextRun, schedule.timeZone, dateFormat),
      })
    : timing;
}

function scheduleTiming(schedule: Schedule, dateFormat: ReturnType<typeof useDateFormat>) {
  const timing =
    schedule.kind === 'once'
      ? schedule.runAt
        ? scheduleDate(schedule.runAt, schedule.timeZone, dateFormat)
        : uiText('common.one_time')
      : scheduleLabel(schedule.cron ?? '', dateFormat);
  return schedule.enabled ? timing : uiText('work.paused', { timing });
}

function EmptyCard({
  icon,
  title,
  text,
  onClick,
}: {
  icon: ReactNode;
  title: string;
  text: string;
  onClick?(): void;
}) {
  const body = (
    <>
      <span className="work-empty-icon" aria-hidden="true">
        {icon}
      </span>
      <span className="work-row-text">
        <span className="work-row-title">{title}</span>
        <span className="work-empty-text">{text}</span>
      </span>
    </>
  );
  return onClick ? (
    <button type="button" className="work-empty" onClick={onClick}>
      {body}
    </button>
  ) : (
    <div className="work-empty">{body}</div>
  );
}

export function PanelWork({
  botId,
  name,
  tasks,
  onOpen,
  onAsk,
}: {
  botId?: string;
  name: string;
  tasks: Task[];
  onOpen(view: WorkView): void;
  onAsk(text: string): void;
}) {
  useInterfaceLanguage();
  const dateFormat = useDateFormat();
  const schedules = usePageData<Schedule[]>(schedulesPath);
  const work = sortWork(tasks, botId);
  const plans = sortSchedules(schedules.data ?? [], botId);
  const allPlans = [...plans.upcoming, ...plans.inactive];
  const more = work.open.length - shown;
  return (
    <>
      <section className="work-section" aria-label={uiText('common.tasks_2')}>
        <div className="work-section-head">
          <h3>{uiText('common.tasks_2')}</h3>
          {(work.open.length > 0 || work.done.length > 0) && (
            <button
              type="button"
              className="work-section-link"
              onClick={() => onOpen({ kind: 'tasks' })}
            >
              {uiText('common.see_all')}
            </button>
          )}
        </div>
        {work.open.length > 0 ? (
          <div className="work-card">
            {work.open.slice(0, shown).map((task) => (
              <WorkRow
                key={task.id}
                assignedId={!botId ? task.botId : null}
                title={
                  !botId && task.delegation ? `${task.delegation.name} · ${task.title}` : task.title
                }
                line={taskHeadline(task)}
                end={<StatusPill task={task} />}
                onOpen={() => onOpen({ kind: 'task', id: task.id })}
              />
            ))}
            {more > 0 && (
              <button type="button" className="work-more" onClick={() => onOpen({ kind: 'tasks' })}>
                {more} {uiText('common.more_open')}
                <ChevronRight size={14} aria-hidden="true" />
              </button>
            )}
          </div>
        ) : (
          <EmptyCard
            icon={<ListChecks size={16} />}
            title={
              work.done.length ? uiText('common.nothing_running') : uiText('work.no_tasks_yet_2')
            }
            text={uiText('work.bigger_jobs_like_research_or', { name })}
          />
        )}
        {work.doneToday.length > 0 && (
          <button type="button" className="work-done" onClick={() => onOpen({ kind: 'tasks' })}>
            <Check size={14} aria-hidden="true" />
            {work.doneToday.length} {uiText('common.done_today')}
          </button>
        )}
      </section>
      <section className="work-section" aria-label={uiText('common.scheduled_2')}>
        <div className="work-section-head">
          <h3>{uiText('common.scheduled_2')}</h3>
          <button
            type="button"
            className="work-section-link"
            onClick={() => onOpen({ kind: 'schedules' })}
          >
            {uiText('common.manage_2')}
          </button>
        </div>
        {schedules.error && !schedules.data ? (
          <Notice kind="error">{schedules.error}</Notice>
        ) : schedules.loading && !schedules.data ? (
          <Loading label={uiText('work.loading_scheduled_tasks')} />
        ) : allPlans.length > 0 ? (
          <div className="work-card">
            {allPlans.slice(0, shown).map((item) => (
              <WorkRow
                key={item.id}
                title={item.title}
                line={scheduleTiming(item, dateFormat)}
                onOpen={() => onOpen({ kind: 'schedule', id: item.id })}
              />
            ))}
            {allPlans.length > shown && (
              <button
                type="button"
                className="work-more"
                onClick={() => onOpen({ kind: 'schedules' })}
              >
                {uiText('common.show_all_2')} {allPlans.length}
                <ChevronRight size={14} aria-hidden="true" />
              </button>
            )}
          </div>
        ) : (
          <EmptyCard
            icon={<CalendarClock size={16} />}
            title={uiText('work.create_your_first_schedule')}
            text={uiText('work.can_do_something_for_you', { name })}
            onClick={() => onAsk(newPlanPrompt)}
          />
        )}
      </section>
    </>
  );
}
