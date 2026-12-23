import { useEffect, useState, type ReactNode } from 'react';
import type { Activity, Schedule, Task } from '../../shared/contracts';
import { taskHeadline } from '../../shared/task-status';
import { usePageData } from '../hooks/use-page-data';
import { schedulesPath } from '../lib/schedule-reconciliation';
import { ScheduleDetail, ScheduleRow } from '../pages/schedule';
import { TaskCard } from '../pages/tasks';
import { NewPlan } from './plan-controls';
import { ScheduleIdeas } from './schedule-ideas';
import { ChevronDown, ChevronLeft } from './icons';
import { Dialog, DialogContent, DialogDescription, DialogTitle, Loading, Notice } from './ui';
import {
  StatusPill,
  WorkRow,
  scheduleWhen,
  sortSchedules,
  sortWork,
  type WorkView,
} from './bot-work';
import { useDateFormat } from '../lib/date-format';
import { desktopRuntimeAvailable } from '../lib/desktop';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

function Group({ label, children }: { label: string; children: ReactNode }) {
  return (
    <section className="work-group" aria-label={label}>
      <h3>{label}</h3>
      <div className="work-card">{children}</div>
    </section>
  );
}

export default function WorkDialog({
  view,
  name,
  botId,
  tasks,
  activity,
  onView,
  onAsk,
  onClose,
}: {
  view: WorkView;
  name: string;
  botId?: string;
  tasks: Task[];
  activity: Activity[];
  onView(view: WorkView): void;
  onAsk(text: string): void;
  onClose(): void;
}) {
  useInterfaceLanguage();
  const dateFormat = useDateFormat();
  const schedules = usePageData<Schedule[]>(schedulesPath);
  const [finishedOpen, setFinishedOpen] = useState(false);
  useEffect(() => {
    window.addEventListener('nod:focus-message', onClose);
    return () => window.removeEventListener('nod:focus-message', onClose);
  }, [onClose]);
  const work = sortWork(tasks, botId);
  const plans = sortSchedules(schedules.data ?? [], botId);
  const ask = (text: string) => {
    onClose();
    onAsk(text);
  };
  const owner = botId ? `${name}’s` : 'Your';
  const task = view.kind === 'task' ? tasks.find((item) => item.id === view.id) : undefined;
  const schedule =
    view.kind === 'schedule' ? schedules.data?.find((item) => item.id === view.id) : undefined;
  const back = (view.kind === 'task' || view.kind === 'schedule') && view.back;
  const head = (title: string, description: string, end?: ReactNode) => (
    <header className="work-dialog-head">
      {back && (
        <button
          type="button"
          className="button button-ghost button-icon"
          aria-label={uiText('common.back')}
          onClick={() => onView(back)}
        >
          <ChevronLeft size={16} aria-hidden="true" />
        </button>
      )}
      <div className="work-dialog-title">
        <DialogTitle>{title}</DialogTitle>
        <DialogDescription>{description}</DialogDescription>
      </div>
      {end}
    </header>
  );
  const openTask = (id: string) => onView({ kind: 'task', id, back: view });
  let body: ReactNode;
  if (view.kind === 'tasks') {
    body = (
      <>
        {head(
          uiText('common.tasks', { owner }),
          uiText('work.open_done_today', {
            count: work.open.length,
            count2: work.doneToday.length,
          }),
        )}
        <div className="work-dialog-body">
          {work.open.length > 0 && (
            <Group label={uiText('common.open_5')}>
              {work.open.map((item) => (
                <WorkRow
                  key={item.id}
                  assignedId={!botId ? item.botId : null}
                  title={
                    !botId && item.delegation
                      ? `${item.delegation.name} · ${item.title}`
                      : item.title
                  }
                  line={taskHeadline(item)}
                  end={<StatusPill task={item} />}
                  onOpen={() => openTask(item.id)}
                />
              ))}
            </Group>
          )}
          {work.done.length > 0 && (
            <Group label={uiText('common.finished')}>
              {(finishedOpen ? work.done : work.done.slice(0, 5)).map((item) => (
                <WorkRow
                  key={item.id}
                  assignedId={!botId ? item.botId : null}
                  title={
                    !botId && item.delegation
                      ? `${item.delegation.name} · ${item.title}`
                      : item.title
                  }
                  line={taskHeadline(item)}
                  onOpen={() => openTask(item.id)}
                />
              ))}
              {work.done.length > 5 && (
                <button
                  type="button"
                  className="work-more"
                  onClick={() => setFinishedOpen(!finishedOpen)}
                >
                  {finishedOpen
                    ? uiText('common.show_less')
                    : uiText('work.show_all', { count: work.done.length })}
                  <ChevronDown size={14} aria-hidden="true" data-open={finishedOpen} />
                </button>
              )}
            </Group>
          )}
          {!work.open.length && !work.done.length && (
            <p className="panel-note">{uiText('work.no_tasks_yet')}</p>
          )}
        </div>
      </>
    );
  } else if (view.kind === 'task') {
    body = task ? (
      <>
        {head(
          task.title,
          botId
            ? uiText('common.s_task', { name })
            : (task.delegation?.name ?? uiText('common.task')),
          <StatusPill task={task} />,
        )}
        <div className="work-dialog-body work-dialog-task">
          <TaskCard key={task.id} task={task} open onAnswered={onClose} />
        </div>
      </>
    ) : (
      <>
        {head(uiText('common.task'), uiText('work.this_task_is_no_longer'))}
        <div className="work-dialog-body">
          <p className="panel-note">{uiText('work.it_may_have_been_removed')}</p>
        </div>
      </>
    );
  } else if (view.kind === 'schedules') {
    body = (
      <>
        {head(
          uiText('common.schedules_2', { owner }),
          desktopRuntimeAvailable()
            ? uiText('work.they_run_only_while_your')
            : uiText('work.repeating_and_one_time_runs'),
          <NewPlan onAsk={ask} />,
        )}
        <div className="work-dialog-body">
          {schedules.error && !schedules.data ? (
            <Notice kind="error">{schedules.error}</Notice>
          ) : !schedules.data ? (
            <Loading label={uiText('common.loading_schedules')} />
          ) : (
            <>
              {plans.upcoming.length > 0 && (
                <div className="schedule-list">
                  {plans.upcoming.map((item) => (
                    <ScheduleRow
                      key={item.id}
                      schedule={item}
                      activity={activity}
                      onAsk={ask}
                      onOpen={() => onView({ kind: 'schedule', id: item.id, back: view })}
                    />
                  ))}
                </div>
              )}
              {plans.inactive.length > 0 && (
                <details className="schedule-inactive" open={!plans.upcoming.length}>
                  <summary>
                    {uiText('common.inactive')} <span>{plans.inactive.length}</span>
                    <ChevronDown size={16} aria-hidden="true" />
                  </summary>
                  <div className="schedule-list">
                    {plans.inactive.map((item) => (
                      <ScheduleRow
                        key={item.id}
                        schedule={item}
                        activity={activity}
                        onAsk={ask}
                        onOpen={() => onView({ kind: 'schedule', id: item.id, back: view })}
                      />
                    ))}
                  </div>
                </details>
              )}
              <ScheduleIdeas first={!plans.upcoming.length && !plans.inactive.length} onAsk={ask} />
            </>
          )}
        </div>
      </>
    );
  } else {
    body = schedule ? (
      <>
        {head(schedule.title, scheduleWhen(schedule, dateFormat))}
        <div className="work-dialog-body">
          <div className="schedule-list">
            <ScheduleDetail
              key={schedule.id}
              schedule={schedule}
              activity={activity}
              onAsk={ask}
              askLabel={uiText('common.ask', { name })}
            />
          </div>
        </div>
      </>
    ) : (
      <>
        {head(
          uiText('common.schedule'),
          schedules.data ? uiText('work.this_schedule_is_no_longer') : uiText('common.loading'),
        )}
        <div className="work-dialog-body">
          {!schedules.data && <Loading label={uiText('common.loading_schedule')} />}
        </div>
      </>
    );
  }
  return (
    <Dialog open onOpenChange={(next) => !next && onClose()}>
      <DialogContent className="work-dialog">{body}</DialogContent>
    </Dialog>
  );
}
