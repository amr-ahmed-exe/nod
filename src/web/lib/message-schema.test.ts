import type { Root } from 'hast';
import rehypeRaw from 'rehype-raw';
import rehypeSanitize from 'rehype-sanitize';
import remarkParse from 'remark-parse';
import remarkRehype from 'remark-rehype';
import { unified } from 'unified';
import { visit } from 'unist-util-visit';
import { expect, test } from 'vitest';
import { messageSchema } from './message-schema';

const remote = 'https://remote.invalid/p?d=synthetic';

test('a rendered reply keeps nothing that loads a remote address without a click', () => {
  const processor = unified()
    .use(remarkParse)
    .use(remarkRehype, { allowDangerousHtml: true })
    .use(rehypeRaw)
    .use(rehypeSanitize, messageSchema);
  const tree = processor.runSync(
    processor.parse(
      [
        `<picture><source srcset="${remote}"><img src="/api/artifacts/abc-1"></picture>`,
        `<source srcset="${remote}" src="${remote}">`,
        `<video poster="${remote}" src="${remote}"><source src="${remote}"></video>`,
        `<audio src="${remote}"></audio>`,
        `<input type="image" src="${remote}">`,
        `<svg><image href="${remote}"/></svg>`,
        `<image src="${remote}">`,
        `<table background="${remote}"><tr><td style="background:url(${remote})">cell</td></tr></table>`,
        `<img src="${remote}" srcset="${remote}" alt="chart">`,
        `![chart](${remote})`,
      ].join('\n\n'),
    ),
  ) as Root;
  const tags: string[] = [];
  const values: string[] = [];
  visit(tree, 'element', (node) => {
    tags.push(node.tagName);
    values.push(JSON.stringify(node.properties));
  });
  expect(values.join()).not.toContain('remote.invalid');
  expect(values.join()).toContain('/api/artifacts/abc-1');
  expect(tags).not.toContain('picture');
  expect(tags).not.toContain('source');
});
