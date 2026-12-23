import { describe, expect, it } from 'vitest';
import type { Activity } from '../../shared/contracts';
import { browsingNow, chatBrowser } from './browser-panel';

const browser = {
  browserId: 'thread-a',
  title: '',
  status: 'running',
  lastActivityAt: '2026-01-01T10:00:00Z',
};

const turn = (since: string, doing: Activity['doing'] = 'model'): Activity => ({
  turnId: 'turn',
  taskId: null,
  title: null,
  step: null,
  site: null,
  since,
  doing,
  quietSince: since,
});

describe('browser panel', () => {
  it('never shows the browser of another chat', () => {
    expect(chatBrowser(browser, 'thread-a', [])).toBe(browser);
    expect(chatBrowser(browser, 'thread-b', [{ sessionId: 'thread-a' }])).toBe(browser);
    expect(chatBrowser(browser, 'thread-b', [{ sessionId: 'thread-b' }])).toBeNull();
    expect(chatBrowser(null, 'thread-a', [])).toBeNull();
  });

  it('does not offer a browser left over from an earlier turn', () => {
    expect(browsingNow(browser, [turn('2026-01-01T09:59:00Z')])).toBe(true);
    expect(browsingNow(browser, [turn('2026-01-01T10:01:00Z')])).toBe(false);
    expect(browsingNow(browser, [turn('2026-01-01T09:59:00Z', 'queued')])).toBe(false);
    expect(browsingNow(browser, [])).toBe(false);
  });
});
