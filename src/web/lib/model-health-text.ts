import type { ModelHealth, ModelHealthRule, ModelProviderLoad } from '../../shared/model-health';
import { uiText } from './chat-language';

export function describeModelLoad(load: { percent: number | null; state: string } | undefined) {
  if (!load || load.state === 'unknown') return '';
  if (load.state === 'full') return uiText('health.at');
  const percent = load.percent === null ? '' : ` ${Math.round(load.percent)} %`;
  return `${uiText(load.state === 'busy' ? 'health.busy' : 'health.idle')}${percent}`;
}

export function secondsLabel(milliseconds: number) {
  if (milliseconds < 1000) return uiText('health.under_1s');
  const seconds = milliseconds / 1000;
  return uiText('health.seconds', {
    seconds: seconds < 10 ? seconds.toFixed(1) : Math.round(seconds),
  });
}

export function agoLabel(from: string, now: number) {
  const seconds = Math.max(0, Math.round((now - new Date(from).getTime()) / 1000));
  if (seconds < 60) return uiText('health.just_now');
  const minutes = Math.round(seconds / 60);
  if (minutes < 60) return uiText('health.minutes', { minutes });
  const hours = Math.round(minutes / 60);
  if (hours < 48) return uiText('health.hours', { hours });
  return uiText('health.days_ago', { days: Math.round(hours / 24) });
}

function loadLabel(provider: ModelProviderLoad | undefined) {
  if (!provider || provider.state === 'unknown') return '';
  const percent = provider.percent === null ? '' : ` (${Math.round(provider.percent)} %)`;
  const word = uiText(`health.load_${provider.state}`);
  const age =
    provider.ageSeconds < 5
      ? uiText('health.just_now')
      : provider.ageSeconds < 90
        ? uiText('health.seconds_2', { seconds: provider.ageSeconds })
        : uiText('health.minutes', { minutes: Math.round(provider.ageSeconds / 60) });
  return uiText('health.provider', { word, percent, age });
}

export function describeModelHealthRule(rule: ModelHealthRule | undefined) {
  if (!rule) return '';
  return uiText('health.rule', {
    fast: uiText('health.seconds', { seconds: Math.round(rule.fastMs / 1000) }),
    slow: uiText('health.seconds', { seconds: Math.round(rule.slowMs / 1000) }),
    replies: rule.recentReplies,
    minutes: rule.recentMinutes,
  });
}

export function describeModelHealth(
  health: ModelHealth | undefined,
  clock: (iso: string) => string,
  now: number = Date.now(),
): { label: string; detail: string; tone: 'good' | 'warn' | 'bad' | 'quiet' } {
  if (!health || health.status === 'unknown')
    return {
      label: uiText('health.not_used'),
      detail: uiText('health.no_times'),
      tone: 'quiet',
    };
  const ago = health.checkedAt ? agoLabel(health.checkedAt, now) : '';
  if (health.status === 'capacity') {
    const kind = uiText(health.kind === 'rate_limited' ? 'health.kind_rate_limited' : 'health.at');
    return {
      label: health.until ? uiText('health.until', { kind, time: clock(health.until) }) : kind,
      detail: health.reason ?? '',
      tone: 'warn',
    };
  }
  if (health.status === 'failing')
    return {
      label: health.kind ? uiText(`health.kind_${health.kind}`) : uiText('health.failing'),
      detail: health.reason ?? '',
      tone: 'bad',
    };
  const provider = loadLabel(health.provider);
  if (health.status === 'stale') {
    const earlier = health.earlierFirstWordMs
      ? uiText('health.earlier', { time: secondsLabel(health.earlierFirstWordMs), ago })
      : '';
    return {
      label: uiText('health.not'),
      detail: [earlier, provider, uiText('health.check')].filter(Boolean).join(' · '),
      tone: 'quiet',
    };
  }
  const last =
    health.lastFirstWordMs === null
      ? ''
      : uiText('health.last', { time: secondsLabel(health.lastFirstWordMs), ago });
  const typical = uiText('health.typical', {
    time: secondsLabel(health.firstWordMs ?? 0),
    count: health.recentReplies,
  });
  const detail = [last, typical, provider].filter(Boolean).join(' · ');
  const percent =
    health.provider?.percent === null || health.provider?.percent === undefined
      ? ''
      : ` (${Math.round(health.provider.percent)} %)`;
  if (health.status === 'full') return { label: uiText('health.provider_2'), detail, tone: 'warn' };
  if (health.status === 'slow') {
    const label =
      health.cause === 'full'
        ? uiText('health.slow_2', { percent })
        : health.cause === 'busy'
          ? uiText('health.slow_3', { percent })
          : uiText(health.cause === 'calm' ? 'health.slow_4' : 'health.slow');
    return { label, detail, tone: 'warn' };
  }
  return {
    label: uiText(health.status === 'fast' ? 'health.fast' : 'health.normal'),
    detail,
    tone: 'good',
  };
}
