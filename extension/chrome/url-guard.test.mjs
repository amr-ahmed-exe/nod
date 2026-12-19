import { describe, expect, it } from 'vitest';
import { checkPublicHttpUrl, isPublicAddress } from './url-guard.js';

describe('checkPublicHttpUrl', () => {
  it('accepts public web addresses and returns the normalized host', () => {
    expect(checkPublicHttpUrl('https://Example.com/a?b=1')).toEqual({
      ok: true,
      url: 'https://example.com/a?b=1',
      host: 'example.com',
    });
    expect(checkPublicHttpUrl('http://93.184.216.34/').ok).toBe(true);
    expect(checkPublicHttpUrl('https://[2606:4700::1111]/').ok).toBe(true);
  });

  it('refuses loopback, private and reserved IPv4 addresses', () => {
    for (const host of [
      '127.0.0.1',
      '10.1.2.3',
      '172.16.0.1',
      '172.31.255.255',
      '192.168.1.1',
      '169.254.169.254',
      '100.64.0.1',
      '0.0.0.0',
      '224.0.0.1',
    ]) {
      expect(checkPublicHttpUrl(`http://${host}/`).ok, host).toBe(false);
    }
  });

  it('refuses IPv6 loopback, local, mapped and translated private addresses', () => {
    for (const host of [
      '[::1]',
      '[fe80::1]',
      '[fd00::1]',
      '[::ffff:127.0.0.1]',
      '[::ffff:7f00:1]',
      '[::ffff:a00:1]',
      '[64:ff9b::a00:1]',
      '[2001:db8::1]',
    ]) {
      expect(checkPublicHttpUrl(`http://${host}/`).ok, host).toBe(false);
    }
  });

  it('refuses local names, single labels, other schemes and embedded credentials', () => {
    for (const url of [
      'http://localhost/',
      'http://printer.local/',
      'http://nas.home.arpa/',
      'http://router.lan/',
      'http://intranet/',
      'http://user:pass@example.com/',
      'file:///C:/secret.txt',
      'chrome://settings',
      'javascript:alert(1)',
      'not a url',
    ]) {
      expect(checkPublicHttpUrl(url).ok, url).toBe(false);
    }
  });
});

describe('isPublicAddress', () => {
  it('accepts public IPv4 and IPv6 addresses and refuses private, mapped and unknown ones', () => {
    for (const address of ['93.184.216.34', '2606:4700::1111', '[2606:4700::1111]']) {
      expect(isPublicAddress(address.replace(/^\[|\]$/g, '')), address).toBe(true);
    }
    for (const address of [
      '10.0.0.7',
      '127.0.0.1',
      '192.168.1.1',
      '169.254.169.254',
      '::1',
      'fe80::1',
      'fd00::1',
      '::ffff:10.0.0.1',
      '::ffff:a00:1',
      '',
      'not an address',
    ]) {
      expect(isPublicAddress(address), address).toBe(false);
    }
  });
});
