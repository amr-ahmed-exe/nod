import { expect, test } from 'vitest';
import type { PlanItem } from '../../shared/contracts';
import { nextLivePlan, planProgress } from './chat-messages';

const step = (text: string, status: PlanItem['status']): PlanItem => ({ text, status });
const running = [step('Read', 'done'), step('Write', 'doing'), step('Send', 'open')];

test('the step list shows while Nod works, stays while a card waits and ends otherwise', () => {
  expect(nextLivePlan(null, undefined, false)).toBeNull();
  expect(nextLivePlan(null, [], false)).toBeNull();
  expect(nextLivePlan(null, running, false)).toEqual({ items: running, ending: false });
  expect(nextLivePlan(running, undefined, true)).toEqual({ items: running, ending: false });
  expect(nextLivePlan(running, undefined, false)).toEqual({ items: running, ending: true });
  const newer = [step('Read', 'done'), step('Write', 'done'), step('Send', 'doing')];
  expect(nextLivePlan(running, newer, false)).toEqual({ items: newer, ending: false });
});

test('the summary counts finished steps and says when all are done', () => {
  expect(planProgress(undefined)).toBeNull();
  expect(planProgress([])).toBeNull();
  expect(planProgress(running)).toEqual({ done: 1, total: 3, complete: false });
  expect(planProgress([step('Only', 'done')])).toEqual({ done: 1, total: 1, complete: true });
  expect(planProgress([step('A', 'blocked'), step('B', 'done')])?.complete).toBe(false);
});
