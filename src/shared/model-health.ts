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

export const modelHealthKey = (connectionId: string, modelId: string) =>
  `${connectionId}:${modelId}`;
