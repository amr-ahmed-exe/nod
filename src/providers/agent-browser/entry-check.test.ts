import { describe, expect, it } from 'vitest';
import { credentialFields } from './credentials.ts';
import { BrowserActionError } from '../../ports/computer.ts';
import { browserErrorMessage } from '../../shared/browser-errors.ts';
import { entryPage, entryRefusalError, entryRefusals, entryRequest } from './entry-check.ts';

describe('private entry roles and requests', () => {
  it('gives every filled field its role so the page check knows which kind of box to expect', () => {
    const base = { threadId: 't', origin: 'https://login.test' };
    expect(
      credentialFields({
        ...base,
        username: 'person',
        password: 'secret-value',
        usernameSelector: '@e1',
        passwordSelector: '@e2',
      }).map((field) => field.role),
    ).toEqual(['username', 'password']);
    expect(
      credentialFields({
        ...base,
        kind: 'identifier',
        username: 'person',
        usernameSelector: '@e1',
      }).map((field) => field.role),
    ).toEqual(['username']);
    expect(
      credentialFields({
        ...base,
        kind: 'otp',
        code: '123456',
        passwordSelector: ['@e1', '@e2', '@e3', '@e4', '@e5', '@e6'],
      }).map((field) => field.role),
    ).toEqual(Array(6).fill('code'));
  });

  it('refuses private entry on a page that is not https unless it is on this computer', () => {
    expect(() => entryRequest('password', 'http://login.test', 1, true)).toThrow(
      expect.objectContaining({ code: 'entry_https' }),
    );
    expect(entryRequest('password', 'http://127.0.0.1:3000', 1, true).origin).toBe(
      'http://127.0.0.1:3000',
    );
    expect(entryRequest('code', 'https://login.test', 6, true).limit).toBe(8);
  });

  it('gives every answer of the page check a plain cause that reaches the owner', () => {
    const answers = [...entryPage.matchAll(/return '([a-z_]+)'/g)].map((match) => match[1]);
    expect(answers.length).toBeGreaterThan(10);
    for (const answer of answers) expect(entryRefusals).toContain(answer);
    for (const refusal of entryRefusals) {
      const message = browserErrorMessage(`entry_${refusal}`);
      expect(message).toMatch(/Nod filled nothing\.$/);
      expect(message!.length).toBeLessThan(200);
      expect(entryRefusalError(refusal).code).toBe(`entry_${refusal}`);
    }
  });

  it('names a bad code or field request without echoing the code or the selector', () => {
    const base = { threadId: 't', origin: 'https://login.test' };
    const code = '482913';
    const wrong = () =>
      credentialFields({
        ...base,
        kind: 'otp',
        code,
        passwordSelector: ['@e1', '@e2'],
      });
    expect(wrong).toThrow(expect.objectContaining({ code: 'entry_code_fields' }));
    const selector = () =>
      credentialFields({
        ...base,
        password: 'pw-private-value',
        passwordSelector: 'input[name=pw-private-value]\0',
      });
    expect(selector).toThrow(BrowserActionError);
    for (const call of [wrong, selector]) {
      try {
        call();
      } catch (error) {
        expect((error as Error).message).not.toContain(code);
        expect((error as Error).message).not.toContain('pw-private-value');
      }
    }
  });
});
