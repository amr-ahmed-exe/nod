import { mkdtemp, rm } from 'node:fs/promises';
import { createServer } from 'node:http';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
import { createAgentBrowserComputer } from './index.ts';

const browserExecutable = process.env.NOD_TEST_BROWSER_EXECUTABLE;

const links = `<title>Synthetic links</title><style>a{display:inline-block}</style>
<a id="page" href="/page">Page</a><a id="card" href="/card"><h3>Card</h3></a><a id="part" href="#notes">Part</a>
<a id="bare" role="link" tabindex="0">Bare</a><a id="hash" href="#">Hash</a><a id="empty" href="">Empty</a>
<a id="script" href="javascript:void 0">Script</a><a id="mail" href="mailto:sam@example.test">Mail</a>
<a id="route" href="#/inbox">Route</a><a id="nested" href="/nested"><button>Nested</button></a>
<a id="method" href="/posts/1" data-method="delete">Method</a><a id="inline" href="/posts/2" onclick="return false">Inline</a>
<a id="save" href="/report.pdf" download>Save</a>
<table><tr aria-label="Invoice 7"><td><section aria-label="Details"><div role="group" aria-label="Actions"><a id="delete" role="link" tabindex="0">Delete</a></div></section></td></tr></table>
<iframe src="/frame"></iframe>`;

describe.skipIf(!browserExecutable)('links in a real browser', () => {
  it('reports whether a clicked link only leads to another address, with every named control around it', async () => {
    const server = createServer((request, response) => {
      response.setHeader('content-type', 'text/html');
      response.end(
        request.url === '/frame'
          ? '<a href="/inner">Framed page</a><a href="#">Framed script</a>'
          : links,
      );
    });
    await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve));
    const origin = `http://127.0.0.1:${(server.address() as { port: number }).port}`;
    const directory = await mkdtemp(join(tmpdir(), 'nod-links-'));
    const computer = createAgentBrowserComputer({
      dataRoot: directory,
      browserExecutable,
      privateNetwork: true,
      headless: true,
    });
    try {
      await computer.act('links', { action: 'open', url: origin });
      const refOf = async (name: string) => {
        const snapshot = (await computer.act('links', { action: 'snapshot' })).text;
        const ref = new RegExp(`link "${name}" \\[ref=(e\\d+)`).exec(snapshot)?.[1];
        expect(ref, `No ${name} link in the snapshot.`).toBeDefined();
        return `@${ref}`;
      };
      const reported = async (names: string[]) => {
        const found: string[] = [];
        for (const name of names) {
          const ref = await refOf(name);
          const css = `#${name.toLowerCase()}`;
          for (const selector of name.startsWith('Framed') ? [ref] : [css, ref]) {
            const page = await computer.currentPage('links', { action: 'click', selector });
            expect(page.controls?.[0]?.role).toBe('link');
            if (page.navigates) found.push(`${name} ${selector === css ? 'css' : 'ref'}`);
          }
        }
        return found;
      };
      expect(
        await reported([
          'Page',
          'Card',
          'Part',
          'Route',
          'Bare',
          'Hash',
          'Empty',
          'Script',
          'Mail',
          'Delete',
          'Method',
          'Inline',
          'Save',
          'Framed page',
          'Framed script',
        ]),
      ).toEqual([
        'Page css',
        'Page ref',
        'Card css',
        'Card ref',
        'Part css',
        'Part ref',
        'Route css',
        'Route ref',
        'Framed page ref',
      ]);
      const nested = await computer.currentPage('links', {
        action: 'click',
        selector: await refOf('Nested'),
      });
      expect(nested.navigates).toBeUndefined();
      const row = await computer.currentPage('links', { action: 'click', selector: '#delete' });
      expect(row.controls?.slice(0, 3)).toEqual([
        { role: 'link', name: 'Delete' },
        { role: 'group', name: 'Actions' },
        { role: 'region', name: 'Details' },
      ]);
      expect(row.controls?.slice(3).map(({ name }) => name)).toContain('Invoice 7');
      await computer.act('links', {
        action: 'evaluate',
        script: "history.pushState(null, '', '#/inbox')",
      });
      expect(await reported(['Route', 'Hash', 'Empty', 'Part'])).toEqual(['Part css', 'Part ref']);
      for (const action of ['hover', 'click'] as const) {
        const step = { action, selector: await refOf('Page') };
        const bound = await computer.currentPage('links', step);
        const after = await computer.act('links', {
          ...step,
          expectOrigin: bound.origin,
          expectUrl: bound.url,
          expectTarget: bound.target,
        });
        if (action === 'click') expect(after.url).toBe(`${origin}/page`);
      }
    } finally {
      await computer.dispose();
      server.closeAllConnections();
      await new Promise<void>((resolve) => server.close(() => resolve()));
      await rm(directory, { recursive: true, force: true, maxRetries: 5 });
    }
  }, 90_000);
});
