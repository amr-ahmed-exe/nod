import type { JobAutomationView } from '../../shared/jobs';

export const applyRuleExample =
  'When a company is marked no luck, apply to its matching jobs on its own careers site. Ask me before the final Submit.';

export type ApplyLimitsInput = { daily: string; perCompany: string };

export function parseApplyLimits(
  input: ApplyLimitsInput,
): { ok: true; value: { daily: number; perCompany: number } } | { ok: false; error: string } {
  const whole = (text: string) => (/^\d{1,3}$/.test(text.trim()) ? Number(text.trim()) : null);
  const daily = whole(input.daily);
  const perCompany = whole(input.perCompany);
  if (daily === null || daily > 20)
    return { ok: false, error: 'Apply chats a day must be a whole number from 0 to 20.' };
  if (perCompany === null || perCompany < 1 || perCompany > 10)
    return { ok: false, error: 'Applications a company must be a whole number from 1 to 10.' };
  return { ok: true, value: { daily, perCompany } };
}

export type AutomationHeadline = { kind: 'success' | 'info' | 'error'; text: string };

export function automationHeadline(view: JobAutomationView): AutomationHeadline {
  if (view.refusal) return { kind: 'info', text: view.refusal };
  if (view.limits.daily === 0)
    return {
      kind: 'info',
      text: 'Automatic apply is off: the daily limit is 0. Raise it to let Nod open apply chats by itself.',
    };
  const source = view.coveredBy === 'schedule' ? 'an enabled schedule instruction' : 'your rules';
  const left = Math.max(0, view.limits.daily - view.limits.startedToday);
  const base = `Automatic apply is on, covered by ${source}. Nod has started ${view.limits.startedToday} of ${view.limits.daily} apply chats today (${left} left).`;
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
