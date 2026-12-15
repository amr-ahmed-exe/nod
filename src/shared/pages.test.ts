import { expect, it } from 'vitest';
import { pageLink } from './pages.ts';

const origin = 'https://nod.example.com';
const open = (href: string, source = `<a href="${href}">Open</a>`) =>
  pageLink(href, source, origin);

it('opens only public https addresses written in the page', () => {
  expect(open('https://example.com/a?b=1')).toBe('https://example.com/a?b=1');
  expect(
    pageLink('https://example.com/?a=1&b=2', '<a href="https://example.com/?a=1&amp;b=2">', origin),
  ).toBe('https://example.com/?a=1&b=2');
  expect(open('https://example.com/?secret=1', 'https://example.com/')).toBeNull();
  for (const href of [
    'http://example.com/',
    'javascript:alert(1)',
    'https://user:pass@example.com/',
    'https://localhost/',
    'https://127.0.0.1/',
    'https://192.168.1.1/',
    'https://[::1]/',
    'https://router.local/',
    `${origin}/vault`,
    '/vault',
  ])
    expect(open(href), href).toBeNull();
});
