import { expect, test } from 'vitest';
import type { Message, PlanItem } from '../../shared/contracts';
import { foldTakeOvers, nextLivePlan, planProgress } from './chat-messages';
import { markdownBlocks } from './markdown';
import { shareState } from './share-state';
import { initialStreamState, streamReducer } from './streams';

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

test('only the newest idle take-over leaves a line in the chat', () => {
  const line = (id: string, streamId?: string) => ({ id, streamId }) as Message;
  const chat = [
    line('a', 'takeover:1'),
    line('b', 'turn:1'),
    line('c', 'takeover:2'),
    line('d'),
  ];
  expect(foldTakeOvers(chat).map((message) => message.id)).toEqual(['b', 'c', 'd']);
  expect(foldTakeOvers([])).toEqual([]);
});

test('a finished reply stays on screen until the saved message takes its place', () => {
  const delta = { threadId: 't', turnId: 'u', streamId: 'turn:u', botId: null };
  let state = streamReducer(initialStreamState, {
    type: 'deltas',
    items: [{ ...delta, text: 'Hello' }],
  });
  state = streamReducer(state, {
    type: 'deltas',
    items: [{ ...delta, text: ' there', done: true }],
  });
  expect(state.active['turn:u']).toMatchObject({ text: 'Hello there', done: true });
  const late = streamReducer(state, { type: 'deltas', items: [{ ...delta, text: '!' }] });
  expect(late.active['turn:u']?.text).toBe('Hello there');
  const saved = streamReducer(state, { type: 'persisted', threadId: 't', streamIds: ['turn:u'] });
  expect(saved.active).toEqual({});
  const read = { type: 'persisted' as const, threadId: 't', streamIds: [], finishedTurnIds: ['u'] };
  const kept = streamReducer(state, { ...read, clearedAt: null });
  expect(kept.active['turn:u']).toBeDefined();
  const cleared = streamReducer(kept, { ...read, clearedAt: '2026-01-02T00:00:00.000Z' });
  expect(cleared.active).toEqual({});
});

test('a refreshed chat state keeps every part that did not change', () => {
  const before = {
    threadId: 't',
    bots: [{ id: 'b', name: 'Bo' }],
    messages: [
      { id: 'a', text: 'one' },
      { id: 'b', text: 'two' },
    ],
  };
  const after = shareState(before, {
    threadId: 't',
    bots: [{ id: 'b', name: 'Bo' }],
    messages: [
      { id: 'a', text: 'one' },
      { id: 'b', text: 'changed' },
    ],
  });
  expect(after.bots).toBe(before.bots);
  expect(after.messages).not.toBe(before.messages);
  expect(after.messages[0]).toBe(before.messages[0]);
});

test('a reply is split into blocks that never change once the next block starts', () => {
  const text = [
    '# Title',
    '',
    'Paragraph',
    '',
    '- a',
    '',
    '- b',
    '',
    '```js',
    'x',
    '',
    'y',
    '```',
    '',
    'End',
  ].join('\n');
  const blocks = markdownBlocks(text);
  expect(blocks).toEqual([
    '# Title\n',
    'Paragraph\n',
    '- a\n\n- b\n',
    '```js\nx\n\ny\n```\n',
    'End',
  ]);
  expect(markdownBlocks(text + ' more').slice(0, -1)).toEqual(blocks.slice(0, -1));
  expect(markdownBlocks('[a][1]\n\n[1]: https://example.com')).toHaveLength(1);
  expect(
    markdownBlocks('<details>\n<summary>More</summary>\n\nHidden text\n\n</details>'),
  ).toHaveLength(1);
});
