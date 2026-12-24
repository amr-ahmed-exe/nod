import type { Root, Text, Element } from 'hast';
import type { Root as MarkdownRoot } from 'mdast';
import remarkInlineLinks from 'remark-inline-links';
import { SKIP, visit } from 'unist-util-visit';
import { currentChatLanguage } from './chat-language';
export { isPlainParagraph } from '../../shared/plain-paragraph';

export function remarkLinkDestinations() {
  return (tree: MarkdownRoot) => {
    remarkInlineLinks()(tree);
    visit(tree, 'link', (node) => {
      node.data = { ...node.data, hProperties: { ...node.data?.hProperties, href: node.url } };
    });
  };
}

export function rehypeMessageBreaks() {
  return (tree: Root) => {
    visit(tree, 'element', (paragraph) => {
      if (['pre', 'code', 'table'].includes(paragraph.tagName)) return SKIP;
      if (paragraph.tagName !== 'p') return;
      visit(paragraph, (node, index, parent) => {
        if (node.type !== 'element') return;
        if (node.tagName === 'pre' || node.tagName === 'code') return SKIP;
        if (node.tagName !== 'br' || index === undefined) return;
        const next = parent?.children[index + 1];
        if (next?.type === 'text' && next.value.startsWith('\n')) next.value = next.value.slice(1);
      });
      return SKIP;
    });
  };
}

const directed = new Set([
  'p',
  'li',
  'ul',
  'ol',
  'h1',
  'h2',
  'h3',
  'h4',
  'h5',
  'h6',
  'blockquote',
  'table',
  'td',
  'th',
]);

const codeSpans = /```[\s\S]*?(?:```|$)|`[^`\n]*`/g;
const technicalWord = /[/\\@_]|[a-z\d-]\.[a-z\d]/i;
const rightToLeft =
  /[\p{Script=Hebrew}\p{Script=Arabic}\p{Script=Syriac}\p{Script=Thaana}\p{Script=Nko}]/u;

type Direction = 'rtl' | 'ltr';

export function textDirection(
  value: string | Root | Element,
  around: Direction | undefined = currentChatLanguage() === 'ar' ? 'rtl' : undefined,
): Direction | undefined {
  let rtl = 0;
  let ltr = 0;
  let technical = false;
  let opensRtl: boolean | undefined;
  const tag = typeof value !== 'string' && value.type === 'element' ? value.tagName : '';
  const list = tag === 'ul' || tag === 'ol';
  const skipped = new Set(list || tag === 'li' ? ['code', 'pre', 'ul', 'ol'] : ['code', 'pre']);
  function count(text: string | Root | Element) {
    if (typeof text === 'string') {
      for (const word of text.split(/\s+/)) {
        if (technicalWord.test(word)) {
          technical = true;
          continue;
        }
        const letter = /\p{L}/u.exec(word)?.[0];
        if (!letter) continue;
        const isRtl = rightToLeft.test(letter);
        opensRtl ??= isRtl;
        if (isRtl) rtl++;
        else ltr++;
      }
      return;
    }
    for (const child of text.children) {
      if (child.type === 'text') count(child.value);
      else if (child.type === 'element' && !skipped.has(child.tagName)) count(child);
    }
  }
  count(typeof value === 'string' ? value.replace(codeSpans, ' ') : value);
  if (!rtl) return ltr || technical ? 'ltr' : undefined;
  if (rtl >= ltr || (list && around === 'rtl')) return 'rtl';
  const leans = [ltr - rtl === 1, opensRtl, around === 'rtl'].filter(Boolean).length;
  return leans >= 2 ? 'rtl' : 'ltr';
}

const blocksInItem = new Set([...directed, 'div', 'input', 'pre']);

function isolate(node: Element, dir: Direction) {
  const children: Element['children'] = [];
  let run: Element | undefined;
  for (const child of node.children) {
    if (child.type === 'comment' || (child.type === 'element' && blocksInItem.has(child.tagName))) {
      run = undefined;
      children.push(child);
      continue;
    }
    if (!run && child.type === 'text' && !child.value.trim()) {
      children.push(child);
      continue;
    }
    if (!run) {
      run = { type: 'element', tagName: 'bdi', properties: { dir }, children: [] };
      children.push(run);
    }
    run.children.push(child);
  }
  node.children = children;
}

export function rehypeTextDirection(message?: Direction) {
  function walk(parent: Root | Element, around?: Direction, side?: Direction) {
    for (const node of parent.children) {
      if (node.type !== 'element' || node.tagName === 'pre' || node.tagName === 'code') continue;
      if (!directed.has(node.tagName)) {
        walk(node, around, side);
        continue;
      }
      const own = textDirection(node, around);
      const item =
        node.tagName === 'li' ||
        (node.tagName === 'p' && parent.type === 'element' && parent.tagName === 'li');
      let dir = own;
      if (item && side && own && own !== side) {
        isolate(node, own);
        dir = side;
      }
      if (dir) node.properties = { ...node.properties, dir };
      const list = ['ul', 'ol', 'li'].includes(node.tagName);
      walk(node, dir ?? around, list ? (dir ?? side) : undefined);
    }
  }
  return (tree: Root) => walk(tree, message);
}

export function rehypeDropBlankMessage() {
  return (tree: Root) => {
    if (tree.children.every((child) => child.type === 'text' && /^[\t\n\f\r ]*$/.test(child.value)))
      tree.children = [];
  };
}

function unlinkCode(node: Element) {
  node.children = node.children.flatMap((child) => {
    if (child.type !== 'element') return [child];
    unlinkCode(child);
    return child.tagName === 'a' ? child.children : [child];
  });
}

export function rehypeLocalLinks() {
  return (tree: Root) => {
    visit(tree, (node, index, parent) => {
      if (node.type === 'element') {
        if (node.tagName === 'code' || node.tagName === 'pre') {
          unlinkCode(node);
          return SKIP;
        }
        if (['a', 'script', 'style', 'textarea', 'title'].includes(node.tagName)) return SKIP;
      }
      if (node.type !== 'text' || index === undefined || !parent) return;
      const parts: (Text | Element)[] = [];
      const pattern = /(?<![\w/:])\/api\/artifacts\/[A-Za-z0-9_-]+(?:[?#][^\s<>"'\[\]()]+)?/g;
      let cursor = 0;
      for (const match of node.value.matchAll(pattern)) {
        if (match.index > cursor)
          parts.push({ type: 'text', value: node.value.slice(cursor, match.index) });
        const destination = match[0].replace(/[.,;:!?]+$/, '');
        parts.push({
          type: 'element',
          tagName: 'a',
          properties: { href: destination },
          children: [{ type: 'text', value: destination }],
        });
        if (destination.length < match[0].length)
          parts.push({ type: 'text', value: match[0].slice(destination.length) });
        cursor = match.index + match[0].length;
      }
      if (!parts.length) return;
      if (cursor < node.value.length) parts.push({ type: 'text', value: node.value.slice(cursor) });
      parent.children.splice(index, 1, ...parts);
      return index + parts.length;
    });
  };
}

const crossBlock =
  /^ {0,3}\[[^\]]+\]:|\[\^|<(?:pre|script|style|textarea)\b|<!--|^ {0,3}<\/?[a-z]/im;
const listItem = /^(?:[-*+]|\d{1,9}[.)])\s/;

export function markdownBlocks(text: string) {
  if (crossBlock.test(text)) return [text];
  const lines = text.split('\n');
  const blocks: string[] = [];
  let first = 0;
  let fence = '';
  let gap = false;
  let list = false;
  lines.forEach((line, index) => {
    const marker = /^ {0,3}(`{3,}|~{3,})(.*)/.exec(line);
    if (fence) {
      if (marker?.[1]![0] === fence[0] && marker[1]!.length >= fence.length && !marker[2]!.trim())
        fence = '';
      return;
    }
    const item = listItem.test(line);
    if (gap && line && !/^\s/.test(line) && !(item && list)) {
      blocks.push(lines.slice(first, index).join('\n'));
      first = index;
    }
    if (first === index) list = item;
    if (marker) fence = marker[1]!;
    gap = !line.trim();
  });
  blocks.push(lines.slice(first).join('\n'));
  return blocks;
}
