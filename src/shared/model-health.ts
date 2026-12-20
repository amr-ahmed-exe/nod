export type ModelHealthStatus = 'working' | 'slow' | 'capacity' | 'failing' | 'unknown';

export type ModelHealthKind =
  | 'at_capacity'
  | 'rate_limited'
  | 'quota_used'
  | 'key_refused'
  | 'model_gone'
  | 'network'
  | 'server_error'
  | 'too_slow';

export interface ModelHealth {
  status: ModelHealthStatus;
  samples: number;
  firstWordMs: number | null;
  tokensPerSecond: number | null;
  limitMs: number;
  checkedAt?: string;
  kind?: ModelHealthKind;
  reason?: string;
  until?: string;
  failedAt?: string;
}

export interface ModelNote {
  line: string;
  kind: 'switched' | 'slow';
}

export function describeModelLoad(load: { percent: number | null; state: string } | undefined) {
  if (!load || load.state === 'unknown') return '';
  if (load.state === 'full') return 'At capacity';
  const percent = load.percent === null ? '' : ` ${Math.round(load.percent)} %`;
  return `${load.state === 'busy' ? 'Busy' : 'Idle'}${percent}`;
}

export const modelHealthKey = (connectionId: string, modelId: string) =>
  `${connectionId}:${modelId}`;

export function secondsLabel(milliseconds: number) {
  if (milliseconds < 1000) return 'under 1 s';
  const seconds = milliseconds / 1000;
  return `${seconds < 10 ? seconds.toFixed(1) : Math.round(seconds)} s`;
}

const failureLabels: Record<ModelHealthKind, string> = {
  at_capacity: 'At capacity',
  rate_limited: 'Rate limited',
  quota_used: 'Quota or balance used up',
  key_refused: 'Key refused',
  model_gone: 'No longer available',
  network: 'Can’t be reached',
  server_error: 'Server error',
  too_slow: 'Too slow to start',
};

export function describeModelHealth(
  health: ModelHealth | undefined,
  clock: (iso: string) => string,
): { label: string; detail: string; tone: 'good' | 'warn' | 'bad' | 'quiet' } {
  const typical = health?.firstWordMs
    ? `Usually starts in ${secondsLabel(health.firstWordMs)}`
    : '';
  if (!health || health.status === 'unknown')
    return { label: 'Not used yet', detail: 'Nod has no times for this model yet.', tone: 'quiet' };
  if (health.status === 'capacity') {
    const kind = health.kind === 'rate_limited' ? 'Rate limited' : 'At capacity';
    return {
      label: health.until ? `${kind} until ${clock(health.until)}` : kind,
      detail: health.reason ?? '',
      tone: 'warn',
    };
  }
  if (health.status === 'failing')
    return {
      label: health.kind ? failureLabels[health.kind] : 'Failing',
      detail: health.reason ?? '',
      tone: 'bad',
    };
  if (health.status === 'slow') return { label: 'Slow', detail: typical, tone: 'warn' };
  return { label: 'Working', detail: typical, tone: 'good' };
}
