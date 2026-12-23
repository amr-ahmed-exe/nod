import type { Schedule, Task } from '../../shared/contracts';
import { routeModel, type WorkUsageResponse } from '../../shared/models';
import type { Bot } from '../../shared/bots';
import { useModels } from '../hooks/use-models';
import { usePageData } from '../hooks/use-page-data';
import { money } from '../lib/money';
import { ModelPicker } from './models';
import {
  botTarget,
  kindNames,
  modelOf,
  scheduleTarget,
  taskTarget,
  workUsagePath,
} from './model-targets';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

export function WorkModel({ task }: { task: Task }) {
  useInterfaceLanguage();
  const models = useModels();
  const usage = usePageData<WorkUsageResponse>(workUsagePath);
  const data = models.data;
  const kind = task.work;
  if (!data || !kind) return null;
  const current = routeModel(data, kind, { task: task.model, schedule: task.scheduleModel });
  if (!current) return null;
  const chosen = modelOf(data, current.selection);
  const follows =
    current.follows === 'task'
      ? uiText('models.its_own_choice')
      : current.follows === 'schedule'
        ? uiText('models.same_as_its_schedule')
        : current.follows === 'light'
          ? uiText('models.same_as_the_light_model', { kind: kindNames[kind] })
          : uiText('models.same_as', { kind: kindNames[kind] });
  return (
    <div className="work-model">
      <span className="work-model-label">{uiText('common.model')}</span>
      <span className="work-model-value">
        <strong>{chosen?.name ?? uiText('common.model_unavailable')}</strong> · {follows}
      </span>
      <ModelPicker
        manageConnections={false}
        target={taskTarget(data, { ...task, work: kind }, usage.data?.tasks[task.id])}
        label={uiText('common.change')}
        appearance="quiet"
      />
    </div>
  );
}

export function ScheduleCost({ schedule }: { schedule: Schedule }) {
  useInterfaceLanguage();
  const models = useModels();
  const usage = usePageData<WorkUsageResponse>(workUsagePath);
  const data = models.data;
  const current = data && routeModel(data, 'schedule', { schedule: schedule.model });
  const name = data && current ? modelOf(data, current.selection)?.name : undefined;
  const spent = usage.data?.schedules[schedule.id];
  const recent = spent ? spent.agentUsd + spent.otherUsd : 0;
  if (schedule.kind !== 'recurring' && recent <= 0) return null;
  return (
    <div className="work-model">
      <span className="work-model-label">{uiText('common.expected_cost')}</span>
      <span className="work-model-value">
        {schedule.monthlyUsd !== null ? (
          <>
            <strong>{uiText('models.a_month', { monthlyUsd: money(schedule.monthlyUsd) })}</strong>
            {schedule.runUsd !== null && ` (≈${money(schedule.runUsd)} a run)`}
            {name && uiText('common.on_2', { name })}
            {recent > 0 && uiText('models.in_the_last_30_days', { recent: money(recent) })}
          </>
        ) : schedule.kind === 'recurring' ? (
          <>
            <strong>{uiText('models.no_estimate_yet')}</strong>
            {recent > 0 && uiText('models.in_the_last_30_days', { recent: money(recent) })}
          </>
        ) : (
          <>
            <strong>{money(recent)}</strong> {uiText('models.in_the_last_30_days_2')}
          </>
        )}
      </span>
    </div>
  );
}

export function ScheduleModel({ schedule }: { schedule: Schedule }) {
  useInterfaceLanguage();
  const models = useModels();
  const usage = usePageData<WorkUsageResponse>(workUsagePath);
  const data = models.data;
  if (!data) return null;
  const current = routeModel(data, 'schedule', { schedule: schedule.model });
  if (!data.connections.some((item) => item.status === 'connected')) return null;
  return (
    <ModelPicker
      manageConnections={false}
      target={scheduleTarget(data, schedule, usage.data?.schedules[schedule.id])}
      label={
        current && !modelOf(data, current.selection)
          ? uiText('common.model_unavailable')
          : undefined
      }
    />
  );
}

export function BotModel({ bot }: { bot: Bot }) {
  const data = useModels().data;
  if (!data) return null;
  return <ModelPicker manageConnections={false} target={botTarget(data, bot)} />;
}
