import { expect, it } from 'vitest';
import { scanEmojiPolicy } from './check-emoji-policy.mjs';

it('keeps emoji out of bot identity and interface chrome', () => {
  expect(scanEmojiPolicy()).toEqual([]);
});
