import { describe, expect, it } from 'vitest';
import { keptEdits } from './kept-edits';

describe('keptEdits', () => {
  it('keeps what was typed while a save was on its way', () => {
    const sent = { name: ' Sam ', intro: 'a' };
    const saved = { name: 'Sam', intro: 'a' };
    expect(keptEdits({ name: ' Sam ', intro: 'a, more' }, sent, saved)).toEqual({
      name: 'Sam',
      intro: 'a, more',
    });
    expect(keptEdits(sent, sent, saved)).toEqual(saved);
    expect(keptEdits([{ body: 'more' }], [{ body: 'a' }], [{ body: 'A' }])).toEqual([
      { body: 'more' },
    ]);
  });
});
