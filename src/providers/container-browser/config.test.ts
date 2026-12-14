import { describe, expect, it } from 'vitest';
import { containerBrowserOptions } from './config.ts';

const gib = 1024 ** 3;

describe('containerBrowserOptions', () => {
  it('keeps two live sessions and evicts idle ones when the container is under 2 GiB', () => {
    const options = containerBrowserOptions('/data', 'x64', gib);
    expect(options.maxLiveSessions).toBe(2);
    expect(options.evictIdleMs).toBe(15_000);
  });

  it('leaves the number of sessions open when memory is not constrained', () => {
    const options = containerBrowserOptions('/data', 'x64', 0);
    expect(options.maxLiveSessions).toBeUndefined();
    expect(options.evictIdleMs).toBeUndefined();
    expect(containerBrowserOptions('/data', 'x64', 4 * gib).maxLiveSessions).toBeUndefined();
  });
});
