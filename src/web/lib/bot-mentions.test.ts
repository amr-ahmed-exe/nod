import { getSchema } from '@tiptap/core';
import { Node as ProseMirrorNode } from '@tiptap/pm/model';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { resolveMentions } from '../../shared/bot-mentions';
import type { BotMention } from '../../shared/contracts';
import { createComposerExtensions } from './composer-editor';
import { composerDisplayMarkdown, composerMarkdown } from './composer-markdown';

const bots = [
  { id: 'a0000001-0000-4000-8000-000000000001', name: 'Scout' },
  { id: 'a0000002-0000-4000-8000-000000000002', name: 'Scout Prime' },
  { id: 'a0000003-0000-4000-8000-000000000003', name: 'Penny' },
];

const names = (text: string, selected?: BotMention[]) =>
  resolveMentions(text, bots, selected).map((item) => `${item.name}@${item.offset}`);

describe('resolveMentions', () => {
  it('finds a tagged bot at the start, after a space and after an opening bracket', () => {
    expect(names('@Scout check this')).toEqual(['Scout@0']);
    expect(names('ask @Penny about it')).toEqual(['Penny@4']);
    expect(names('(@Penny) and @scout')).toEqual(['Penny@1', 'scout@13']);
  });

  it('prefers the longest bot name and ignores a name that continues into a word', () => {
    expect(names('@Scout Prime now')).toEqual(['Scout Prime@0']);
    expect(names('@Scouting is not a tag')).toEqual([]);
    expect(names('mail me@Scout or a@@Penny')).toEqual([]);
  });

  it('skips code fences, inline code, links and escaped marks', () => {
    const last = (text: string) => [`Penny@${text.lastIndexOf('@Penny')}`];
    for (const text of [
      '```\n@Scout\n```\n@Penny',
      'run `@Scout` then @Penny',
      '[@Scout](https://example.com) and @Penny',
      '~~~\n@Scout\n~~~\n@Penny',
    ])
      expect(names(text)).toEqual(last(text));
    expect(names('~~~\n@Scout\n~~~')).toEqual([]);
    expect(names('\\[@Scout] and @Penny')).toEqual(['Scout@2', 'Penny@14']);
  });

  it('keeps a pinned mention at its offset and drops text that is not a bot', () => {
    const pin: BotMention = { botId: bots[2].id, name: 'Penny', offset: 6 };
    expect(resolveMentions('hello @Penny', bots, [pin])).toEqual([pin]);
    expect(names('@Nobody and @Penny')).toEqual(['Penny@12']);
  });

  it('stops at one hundred mentions', () => {
    expect(resolveMentions('@Penny '.repeat(150), bots)).toHaveLength(100);
  });
});

describe('composer markdown with a bot mention', () => {
  const schema = getSchema(
    createComposerExtensions({ submit: () => undefined, upload: () => undefined }),
  );
  const document = (content: object[]) =>
    ProseMirrorNode.fromJSON(schema, {
      type: 'doc',
      content: [{ type: 'paragraph', content }],
    });

  it('writes the mention as text and records its offset', () => {
    const pins: BotMention[] = [];
    const doc = document([
      { type: 'text', text: 'Ask ' },
      { type: 'botMention', attrs: { botId: bots[0].id, name: 'Scout' } },
      { type: 'text', text: ' to check ' },
      { type: 'botMention', attrs: { botId: bots[2].id, name: 'Penny' } },
    ]);
    expect(composerMarkdown(doc, pins)).toBe('Ask @Scout to check @Penny');
    expect(pins).toEqual([
      { botId: bots[0].id, name: 'Scout', offset: 4 },
      { botId: bots[2].id, name: 'Penny', offset: 20 },
    ]);
    expect(resolveMentions('Ask @Scout to check @Penny', bots, pins)).toEqual(pins);
  });

  afterEach(() => vi.unstubAllGlobals());

  it('keeps the offsets of mentions that follow escaped text', () => {
    vi.stubGlobal('window', { location: { origin: 'http://localhost' } });
    const pins: BotMention[] = [];
    const doc = document([
      { type: 'text', text: '1. not a list *' },
      { type: 'botMention', attrs: { botId: bots[2].id, name: 'Penny' } },
    ]);
    const text = composerMarkdown(doc, pins);
    expect(text.slice(pins[0].offset, pins[0].offset + 6)).toBe('@Penny');
    const shown: BotMention[] = pins.map((pin) => ({ ...pin }));
    const display = composerDisplayMarkdown(doc, shown);
    expect(
      display.slice(
        shown[0].displayOffset ?? shown[0].offset,
        (shown[0].displayOffset ?? shown[0].offset) + 6,
      ),
    ).toBe('@Penny');
  });
});
