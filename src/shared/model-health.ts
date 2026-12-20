export type ModelHealthStatus =
  'fast' | 'normal' | 'slow' | 'full' | 'stale' | 'capacity' | 'failing' | 'unknown';

export interface ModelHealthRule {
  fastMs: number;
  slowMs: number;
  recentMinutes: number;
  recentReplies: number;
}

export interface ModelProviderLoad {
  state: 'idle' | 'busy' | 'full' | 'unknown';
  percent: number | null;
  ageSeconds: number;
}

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
  recentReplies: number;
  firstWordMs: number | null;
  lastFirstWordMs: number | null;
  earlierFirstWordMs: number | null;
  cause?: 'busy' | 'full' | 'calm';
  provider?: ModelProviderLoad;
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

export function agoLabel(from: string, now: number) {
  const seconds = Math.max(0, Math.round((now - new Date(from).getTime()) / 1000));
  if (seconds < 60) return 'just now';
  const minutes = Math.round(seconds / 60);
  if (minutes < 60) return `${minutes} min ago`;
  const hours = Math.round(minutes / 60);
  if (hours < 48) return `${hours} h ago`;
  return `${Math.round(hours / 24)} d ago`;
}

function loadLabel(provider: ModelProviderLoad | undefined) {
  if (!provider || provider.state === 'unknown') return '';
  const percent = provider.percent === null ? '' : ` (${Math.round(provider.percent)} %)`;
  const word = provider.state === 'full' ? 'full' : provider.state === 'busy' ? 'busy' : 'idle';
  const age =
    provider.ageSeconds < 5
      ? 'just now'
      : provider.ageSeconds < 90
        ? `${provider.ageSeconds} s ago`
        : `${Math.round(provider.ageSeconds / 60)} min ago`;
  return `Provider ${word}${percent}, read ${age}`;
}

export function describeModelHealthRule(rule: ModelHealthRule | undefined) {
  if (!rule) return '';
  const fast = `${Math.round(rule.fastMs / 1000)} s`;
  const slow = `${Math.round(rule.slowMs / 1000)} s`;
  return `Fast starts in under ${fast}, Normal in ${fast} to ${slow}, Slow in ${slow} or more. The colour follows the typical (median) start of up to ${rule.recentReplies} replies from the last ${rule.recentMinutes} minutes, plus the provider’s load when it publishes one.`;
}

export function describeModelHealth(
  health: ModelHealth | undefined,
  clock: (iso: string) => string,
  now: number = Date.now(),
): { label: string; detail: string; tone: 'good' | 'warn' | 'bad' | 'quiet' } {
  if (!health || health.status === 'unknown')
    return { label: 'Not used yet', detail: 'Nod has no times for this model yet.', tone: 'quiet' };
  const ago = health.checkedAt ? agoLabel(health.checkedAt, now) : '';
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
  const provider = loadLabel(health.provider);
  if (health.status === 'stale') {
    const earlier = health.earlierFirstWordMs
      ? `Earlier it started in ${secondsLabel(health.earlierFirstWordMs)}, ${ago}`
      : '';
    return {
      label: 'Not checked recently',
      detail: [earlier, provider, 'Check now to see how it is.'].filter(Boolean).join(' · '),
      tone: 'quiet',
    };
  }
  const last =
    health.lastFirstWordMs === null
      ? ''
      : `Last start ${secondsLabel(health.lastFirstWordMs)}, ${ago}`;
  const count = `${health.recentReplies} ${health.recentReplies === 1 ? 'reply' : 'replies'}`;
  const detail = [last, `typical ${secondsLabel(health.firstWordMs ?? 0)} over ${count}`, provider]
    .filter(Boolean)
    .join(' · ');
  const percent =
    health.provider?.percent === null || health.provider?.percent === undefined
      ? ''
      : ` (${Math.round(health.provider.percent)} %)`;
  if (health.status === 'full') return { label: 'Provider is full', detail, tone: 'warn' };
  if (health.status === 'slow') {
    const label =
      health.cause === 'full'
        ? `Slow: the provider is full${percent}`
        : health.cause === 'busy'
          ? `Slow: the provider is busy${percent}`
          : health.cause === 'calm'
            ? 'Slow, and the provider does not look busy'
            : 'Slow';
    return { label, detail, tone: 'warn' };
  }
  return { label: health.status === 'fast' ? 'Fast' : 'Normal', detail, tone: 'good' };
}
