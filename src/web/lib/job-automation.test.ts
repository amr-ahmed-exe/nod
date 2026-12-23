import { beforeAll, describe, expect, it } from 'vitest';
import { interfaceReady } from './chat-language';
import type { JobAutomationView } from '../../shared/jobs';
import { automationHeadline, limitsChanged, parseApplyLimits } from './job-automation';

beforeAll(() => interfaceReady);

const view = (change: Partial<JobAutomationView> = {}): JobAutomationView => ({
  rules: '',
  paused: false,
  coveredBy: 'rules',
  refusal: null,
  limits: { daily: 3, perCompany: 2, startedToday: 1 },
  waiting: 0,
  status: null,
  ...change,
});

describe('apply limits', () => {
  it('accepts whole numbers inside the server bounds and nothing else', () => {
    expect(parseApplyLimits({ daily: '0', perCompany: '1' })).toEqual({
      ok: true,
      value: { daily: 0, perCompany: 1 },
    });
    expect(parseApplyLimits({ daily: '20', perCompany: '10' }).ok).toBe(true);
    for (const bad of ['', '-1', '21', '2.5', 'two', '1e1']) {
      expect(parseApplyLimits({ daily: bad, perCompany: '2' }).ok).toBe(false);
    }
    for (const bad of ['', '0', '11', ' x ']) {
      expect(parseApplyLimits({ daily: '3', perCompany: bad }).ok).toBe(false);
    }
  });

  it('sees a change only when both numbers are valid and differ', () => {
    expect(limitsChanged(view(), { daily: '3', perCompany: '2' })).toBe(false);
    expect(limitsChanged(view(), { daily: '4', perCompany: '2' })).toBe(true);
    expect(limitsChanged(view(), { daily: 'x', perCompany: '2' })).toBe(false);
  });
});

describe('automation headline', () => {
  it('keeps the specific refusal reason the server gave', () => {
    const reason = 'Automatic apply did not start: preparation is paused.';
    expect(automationHeadline(view({ refusal: reason, paused: true }))).toEqual({
      kind: 'info',
      text: reason,
    });
  });

  it('says the limit is off when the daily limit is 0', () => {
    const headline = automationHeadline(
      view({ limits: { daily: 0, perCompany: 2, startedToday: 0 } }),
    );
    expect(headline.text).toContain('daily limit is 0');
  });

  it('reports what the rule covers and how many chats are left today', () => {
    const headline = automationHeadline(view({ coveredBy: 'schedule' }));
    expect(headline.kind).toBe('success');
    expect(headline.text).toContain('enabled schedule instruction');
    expect(headline.text).toContain('1 of 3');
    expect(headline.text).toContain('2 left');
  });

  it('adds why Nod is waiting', () => {
    const headline = automationHeadline(
      view({
        status: {
          state: 'waiting',
          reason: 'Quiet hours are on, so Nod waits until they end.',
          started: 0,
          at: '2026-01-01T00:00:00.000Z',
        },
      }),
    );
    expect(headline.kind).toBe('info');
    expect(headline.text).toContain('Quiet hours are on');
  });
});
