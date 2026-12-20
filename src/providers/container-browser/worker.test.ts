import { describe, expect, it } from 'vitest';
import { BrowserActionError } from '../../ports/computer.ts';
import { RuntimeTimeLimitError } from '../process.ts';
import { browserFailure } from './worker.ts';

describe('what the private browser tells the app about a failure', () => {
  it('carries the code of an error Nod wrote and its detail', () => {
    expect(browserFailure(new BrowserActionError('entry_hidden'), false)).toEqual({
      error: 'entry_hidden',
    });
    expect(
      browserFailure(new BrowserActionError('browser_not_open', 'Open a page.'), false),
    ).toEqual({ error: 'browser_not_open', detail: 'Open a page.' });
    expect(browserFailure(new RuntimeTimeLimitError(), false).error).toBe('unavailable');
  });

  it('never carries the message of any other error, so a typed or page value stays out', () => {
    const secret = 'typed-secret-4821';
    for (const error of [
      new Error(`field ${secret} at https://login.test/a?token=${secret}`),
      Object.assign(new Error(secret), { statusCode: 500 }),
      secret,
    ]) {
      const failure = browserFailure(error, false);
      expect(failure).toEqual({ error: 'unavailable' });
      expect(JSON.stringify(failure)).not.toContain(secret);
    }
    expect(browserFailure(Object.assign(new Error(secret), { statusCode: 423 }), false)).toEqual({
      error: 'locked',
    });
  });

  it('says cancelled without a cause when the request was cancelled', () => {
    expect(browserFailure(new BrowserActionError('entry_hidden'), true)).toEqual({
      error: 'cancelled',
    });
  });
});
