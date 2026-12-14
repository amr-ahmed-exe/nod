import { describe, expect, it } from 'vitest';
import { presentationSchema } from '../../shared/presentation';
import type { Bot } from '../../shared/bots';
import { botLine, chatUnread } from './bots';
import { latestChatReadCursor, mergeChatReadCursor, unreadChatMessageIds } from './chat-unread';

const bot = (patch: Partial<Bot>) =>
  ({
    id: 'a0000001-0000-4000-8000-000000000001',
    job: 'Travel',
    status: 'idle',
    question: null,
    lastMessage: null,
    latestReply: null,
    ...patch,
  }) as Bot;

describe('botLine', () => {
  it('shows the open question first when the bot needs the owner', () => {
    expect(botLine(bot({ status: 'needs_you', question: 'Which **day**?' }))).toBe(
      'Needs you: Which day?',
    );
  });

  it('prefixes the owner message and falls back to the job', () => {
    const at = '2026-01-01T00:00:00.000Z';
    expect(botLine(bot({ lastMessage: { from: 'owner', text: 'hi', at } }))).toBe('You: hi');
    expect(botLine(bot({ lastMessage: { from: 'bot', text: 'done', at } }))).toBe('done');
    expect(botLine(bot({}))).toBe('Travel');
    expect(botLine(bot({ job: '' }))).toBe('No messages yet');
  });
});

describe('unread cursors', () => {
  const latest = { id: 'm1', at: '2026-01-02T00:00:00.000Z' };

  it('marks a bot unread until the cursor reaches its latest reply', () => {
    const target = bot({ latestReply: latest });
    expect(chatUnread(target, {})).toBe(true);
    expect(chatUnread(target, { [target.id]: '2026-01-01T00:00:00.000Z' })).toBe(true);
    expect(chatUnread(target, { [target.id]: latest.at })).toBe(false);
    expect(chatUnread(bot({}), {})).toBe(false);
  });

  it('counts only assistant messages after the read cursor and never moves it back', () => {
    const a = '2026-01-01T00:00:00.000Z';
    const b = '2026-01-02T00:00:00.000Z';
    const id = (n: number) => `00000000-0000-4000-8000-00000000000${n}`;
    const messages = [
      { id: id(1), role: 'assistant' as const, createdAt: a },
      { id: id(2), role: 'assistant' as const, createdAt: b },
      { id: id(3), role: 'user' as const, createdAt: b },
    ];
    const cursor = latestChatReadCursor([messages[0]]);
    expect([...unreadChatMessageIds(messages, cursor)]).toEqual([id(2)]);
    expect(mergeChatReadCursor(latestChatReadCursor(messages), cursor).createdAt).toBe(b);
  });
});

describe('pass card', () => {
  const card = {
    version: 1,
    type: 'pass',
    title: 'Hand over',
    sources: [],
    botId: 'a0000001-0000-4000-8000-000000000001',
    body: 'Book the table for two.',
  };

  it('accepts a pass to a bot id and rejects anything else', () => {
    expect(presentationSchema.safeParse(card).success).toBe(true);
    expect(presentationSchema.safeParse({ ...card, botId: 'not-an-id' }).success).toBe(false);
    expect(presentationSchema.safeParse({ ...card, extra: 1 }).success).toBe(false);
  });
});
