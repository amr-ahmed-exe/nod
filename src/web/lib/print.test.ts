import { expect, test } from 'vitest';
import { printSandbox, printSource } from './print';

test('print frames run only the print command, without same-origin, network or page scripts', () => {
  const nonce = 'a'.repeat(32);
  const content =
    '<meta http-equiv="refresh" content="0;url=https://remote.invalid/?d=synthetic&x=1"><script>top.postMessage("synthetic-page-script","*")</script>';
  const source = printSource(content, nonce);
  const policy = `default-src 'none'; script-src 'nonce-${nonce}'; style-src 'unsafe-inline'; img-src data: blob:; font-src data:; base-uri 'none'; form-action 'none'`;
  const [shell, framed, rest] = source.split(/ srcdoc="([^"]*)"/);
  expect(printSandbox.split(' ').sort()).toEqual(['allow-modals', 'allow-scripts']);
  expect(shell).toContain(`<meta http-equiv="Content-Security-Policy" content="${policy}">`);
  expect(shell).toContain(`<iframe title="Print" sandbox="${printSandbox}"`);
  expect(shell + rest).not.toContain('synthetic');
  const page = framed.replaceAll('&quot;', '"').replaceAll('&amp;', '&');
  expect(page.endsWith(content)).toBe(true);
  expect((page.match(/nonce="/g) ?? []).length).toBe(1);
  expect(page.indexOf(policy)).toBeLessThan(page.indexOf('synthetic-page-script'));
});
