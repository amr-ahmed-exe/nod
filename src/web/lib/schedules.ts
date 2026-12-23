import { formatClockTime, formatDateTime, type DateFormat } from './date-format';
import { readSchedule, type ScheduleFrequency } from '../../shared/schedule-timing';
import { currentInterfaceLanguage, uiText } from './chat-language';

export { readSchedule, type ScheduleFrequency } from '../../shared/schedule-timing';

export function weekdayName(day: number) {
  return new Intl.DateTimeFormat(currentInterfaceLanguage(), {
    weekday: 'long',
    timeZone: 'UTC',
  }).format(Date.UTC(2023, 0, 1 + day));
}

function joinWords(values: string[]) {
  const language = currentInterfaceLanguage() === 'ar' ? 'ar' : 'en-GB';
  return new Intl.ListFormat(language, { type: 'conjunction' }).format(values);
}

function weekdayLabel(weekday: string) {
  if (weekday === '*') return uiText('common.every_2');
  if (weekday === '1-5') return uiText('schedule.every_weekday');
  if (!/^[0-7](,[0-7])*$/.test(weekday)) return undefined;
  const values = [...new Set(weekday.split(',').map((value) => Number(value) % 7))].sort(
    (a, b) => ((a + 6) % 7) - ((b + 6) % 7),
  );
  if (values.length === 2 && values.includes(0) && values.includes(6))
    return uiText('schedule.every_weekend');
  return uiText('schedule.every_day_named', { days: joinWords(values.map(weekdayName)) });
}

export const newPlanPrompt = () => uiText('schedule.new_prompt');

export function scheduleExpression(
  frequency: ScheduleFrequency,
  time: string,
  day: string,
  original?: string,
) {
  if (frequency === 'custom') {
    if (original) return original;
    throw new Error(uiText('schedule.choose_frequency'));
  }
  const match = /^(\d{2}):(\d{2})$/.exec(time);
  if (!match || Number(match[1]) > 23 || Number(match[2]) > 59)
    throw new Error(uiText('schedule.choose_time'));
  if (frequency === 'weekly' && !/^[0-6]$/.test(day)) throw new Error(uiText('schedule.choose_weekday'));
  if (frequency === 'monthly' && !/^([1-9]|[12]\d|3[01])$/.test(day))
    throw new Error(uiText('schedule.choose_monthday'));
  const weekday =
    frequency === 'weekly'
      ? day
      : frequency === 'weekdays'
        ? '1-5'
        : frequency === 'weekends'
          ? '0,6'
          : '*';
  return `${Number(match[2])} ${Number(match[1])} ${frequency === 'monthly' ? day : '*'} * ${weekday}`;
}

export function scheduleLabel(cron: string, format?: DateFormat) {
  const clock = (time: string) => formatClockTime(time, format);
  const value = readSchedule(cron);
  if (value.frequency !== 'custom') {
    const frequency =
      value.frequency === 'daily'
        ? uiText('common.every_2')
        : value.frequency === 'weekdays'
          ? uiText('schedule.every_weekday')
          : value.frequency === 'weekends'
            ? uiText('schedule.every_weekend')
            : value.frequency === 'monthly'
              ? uiText(
                  Number(value.day) > 28 ? 'schedule.monthly_long' : 'schedule.monthly_every',
                  { day: value.day },
                )
              : uiText('schedule.every_day_named', { days: weekdayName(Number(value.day)) });
    return uiText('schedule.at', { frequency, time: clock(value.time) });
  }
  const custom = () => uiText('schedule.custom');
  const fields = cron.trim().split(/\s+/);
  if (fields.length !== 5) return custom();
  const [minute, hour, day, month, weekday] = fields;
  const days = weekdayLabel(weekday);
  if (
    day === '*' &&
    month === '*' &&
    days &&
    /^\d{1,2}$/.test(minute) &&
    Number(minute) < 60 &&
    /^\d{1,2}(,\d{1,2})+$/.test(hour) &&
    hour.split(',').every((value) => Number(value) < 24)
  ) {
    const times = [...new Set(hour.split(',').map(Number))]
      .sort((a, b) => a - b)
      .map((value) => clock(`${String(value).padStart(2, '0')}:${minute.padStart(2, '0')}`));
    return uiText('schedule.at', { frequency: days, time: joinWords(times) });
  }
  if (day === '*' && month === '*' && weekday === '*') {
    if (hour === '*') {
      const interval = minute === '*' ? 1 : Number(/^\*\/(\d{1,2})$/.exec(minute)?.[1]);
      if (interval > 0 && interval < 60 && 60 % interval === 0)
        return uiText('schedule.every_minutes', { count: interval });
      if (/^\d{1,2}$/.test(minute) && Number(minute) < 60)
        return Number(minute) === 0
          ? uiText('ideas.every_hour')
          : uiText('schedule.hourly_at', { minute: minute.padStart(2, '0') });
    }
    const interval = Number(/^\*\/(\d{1,2})$/.exec(hour)?.[1]);
    if (minute === '0' && interval > 0 && interval < 24 && 24 % interval === 0)
      return uiText('schedule.every_hours', { count: interval });
  }
  return custom();
}

export function scheduleLocalTime(value: string, timeZone: string) {
  const parts = new Intl.DateTimeFormat('en-CA', {
    timeZone,
    year: 'numeric',
    month: '2-digit',
    day: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
    hourCycle: 'h23',
  }).formatToParts(new Date(value));
  const part = (type: Intl.DateTimeFormatPartTypes) =>
    parts.find((item) => item.type === type)!.value;
  return {
    date: `${part('year')}-${part('month')}-${part('day')}`,
    time: `${part('hour')}:${part('minute')}`,
  };
}

export function scheduleRunAt(date: string, time: string, timeZone: string) {
  if (!/^\d{4}-\d{2}-\d{2}$/.test(date) || !/^\d{2}:\d{2}$/.test(time))
    throw new Error(uiText('schedule.choose_date_time'));
  const wallTime = `${date}T${time}:00.000Z`;
  const reference = Date.parse(wallTime);
  if (!Number.isFinite(reference) || new Date(reference).toISOString() !== wallTime)
    throw new Error(uiText('schedule.valid_date_time'));
  const offsets = new Set<number>();
  for (const hours of [-36, 0, 36]) {
    const instant = reference + hours * 3_600_000;
    const local = scheduleLocalTime(new Date(instant).toISOString(), timeZone);
    offsets.add(Date.parse(`${local.date}T${local.time}:00.000Z`) - instant);
  }
  const matches = [...offsets]
    .map((offset) => new Date(reference - offset).toISOString())
    .filter((instant) => {
      const local = scheduleLocalTime(instant, timeZone);
      return local.date === date && local.time === time;
    });
  if (matches.length !== 1)
    throw new Error(
      matches.length
        ? uiText('schedule.time_twice')
        : uiText('schedule.time_missing'),
    );
  return matches[0];
}

export function scheduleDate(value: string, timeZone: string, format?: DateFormat) {
  try {
    if (!Number.isFinite(Date.parse(value))) throw new Error();
    return formatDateTime(value, format, { timeZone });
  } catch {
    return uiText('schedule.time_unavailable');
  }
}
