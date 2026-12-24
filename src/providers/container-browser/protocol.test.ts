import { randomUUID } from 'node:crypto';
import { describe, expect, it } from 'vitest';
import { browserEntryCheck, browserImageNumber, browserRequest } from './protocol.ts';

const identity = { id: randomUUID(), namespace: `sk-${'a'.repeat(24)}` };

describe('browser bridge requests carry the bot', () => {
  it('accepts a bounded bot id and rejects an unsafe one', () => {
    const request = { ...identity, method: 'currentPage', threadId: 'thread-1' };
    expect(browserRequest.parse({ ...request, botId: 'bot-1' }).botId).toBe('bot-1');
    expect(browserRequest.parse(request).botId).toBeUndefined();
    for (const botId of ['../escape', '', 'a'.repeat(101), 'bot 1'])
      expect(() => browserRequest.parse({ ...request, botId })).toThrow();
  });

  it('requires a bot id to retire a profile and takes no thread', () => {
    expect(browserRequest.parse({ ...identity, method: 'retire', botId: 'bot-1' }).method).toBe(
      'retire',
    );
    expect(() => browserRequest.parse({ ...identity, method: 'retire' })).toThrow();
    expect(() =>
      browserRequest.parse({ ...identity, method: 'retire', botId: 'bot-1', threadId: 't' }),
    ).toThrow();
  });

  it('says hello without a thread or a page and carries the entry check number', () => {
    expect(browserRequest.parse({ ...identity, method: 'hello', botId: 'bot-1' }).method).toBe(
      'hello',
    );
    expect(() =>
      browserRequest.parse({ ...identity, method: 'hello', threadId: 'thread-1' }),
    ).toThrow();
    expect(Number.isInteger(browserEntryCheck) && browserEntryCheck >= 1).toBe(true);
    expect(browserImageNumber).toBeGreaterThanOrEqual(browserEntryCheck);
  });
});
