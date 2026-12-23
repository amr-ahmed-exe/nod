import type { JobAutomationView } from '../../shared/jobs';
import { uiText } from './chat-language';

export const applyRuleExample =
  'When a company is marked no luck, apply to its matching jobs on its own careers site. Ask me before the final Submit.';

export type ApplyLimitsInput = { daily: string; perCompany: string };

export function parseApplyLimits(
  input: ApplyLimitsInput,
): { ok: true; value: { daily: number; perCompany: number } } | { ok: false; error: string } {
  const whole = (text: string) => (/^\d{1,3}$/.test(text.trim()) ? Number(text.trim()) : null);
  const daily = whole(input.daily);
  const perCompany = whole(input.perCompany);
  if (daily === null || daily > 20) return { ok: false, error: uiText('jobs.chats_range') };
  if (perCompany === null || perCompany < 1 || perCompany > 10)
    return { ok: false, error: uiText('jobs.company_range') };
  return { ok: true, value: { daily, perCompany } };
}

export type AutomationHeadline = { kind: 'success' | 'info' | 'error'; text: string };

export function automationHeadline(view: JobAutomationView): AutomationHeadline {
  if (view.refusal) return { kind: 'info', text: view.refusal };
  if (view.limits.daily === 0)
    return {
      kind: 'info',
      text: uiText('jobs.apply_off'),
    };
  const source =
    view.coveredBy === 'schedule' ? uiText('jobs.by_schedule') : uiText('jobs.by_rules');
  const left = Math.max(0, view.limits.daily - view.limits.startedToday);
  const base = uiText('jobs.apply_on', {
    source,
    startedToday: view.limits.startedToday,
    daily: view.limits.daily,
    left,
  });
  if (view.status?.state === 'waiting')
    return { kind: 'info', text: `${base} ${view.status.reason}` };
  return { kind: 'success', text: base };
}

export function limitsChanged(view: JobAutomationView, input: ApplyLimitsInput) {
  const parsed = parseApplyLimits(input);
  return (
    parsed.ok &&
    (parsed.value.daily !== view.limits.daily || parsed.value.perCompany !== view.limits.perCompany)
  );
}
