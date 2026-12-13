import { expect, test } from 'vitest';
import { printSandbox, printSource } from './print';

test('print frames run only the print command, without same-origin, network or page scripts', () => {
  const nonce = 'a'.repeat(32);
  const source = printSource(
    '<script>top.postMessage("synthetic-page-script","*")</script><p>synthetic</p>',
    nonce,
  );
  const policy = /http-equiv="Content-Security-Policy" content="([^"]+)"/.exec(source)![1];
  expect(printSandbox.split(' ').sort()).toEqual(['allow-modals', 'allow-scripts']);
  expect(policy).toBe(
    `default-src 'none'; script-src 'nonce-${nonce}'; style-src 'unsafe-inline'; img-src data: blob:; font-src data:; base-uri 'none'; form-action 'none'`,
  );
  expect((source.match(/nonce="/g) ?? []).length).toBe(1);
  expect(source.indexOf('Content-Security-Policy')).toBeLessThan(
    source.indexOf('synthetic-page-script'),
  );
});
