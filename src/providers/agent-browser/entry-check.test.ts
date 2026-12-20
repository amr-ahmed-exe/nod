import { describe, expect, it } from 'vitest';
import { credentialFields } from './credentials.ts';
import { entryRefusal, entryRequest } from './entry-check.ts';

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
    expect(() => entryRequest('password', 'http://login.test', 1, true)).toThrow('https');
    expect(entryRequest('password', 'http://127.0.0.1:3000', 1, true).origin).toBe(
      'http://127.0.0.1:3000',
    );
    expect(entryRequest('code', 'https://login.test', 6, true).limit).toBe(8);
  });

  it('turns a refusal code into a plain reason and ignores an unknown one', () => {
    expect(entryRefusal('not_password')).toContain('password field');
    expect(entryRefusal('constructor')).toBeUndefined();
  });
});
