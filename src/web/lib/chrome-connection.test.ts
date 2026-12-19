import { describe, expect, it } from 'vitest';
import {
  checkedBrowsers,
  connectionState,
  listNames,
  type ChromeStatus,
} from './chrome-connection';

const base: ChromeStatus = {
  available: true,
  enabled: true,
  running: true,
  browsers: ['Google Chrome', 'Microsoft Edge'],
  registered: ['Microsoft Edge'],
  connected: false,
  disconnectedByOwner: false,
  extensionSeen: false,
  extensionVersion: null,
  profileName: null,
  activeHost: null,
  extensionFolder: null,
  error: null,
};

describe('the Chrome connection state', () => {
  it('tells apart no browser, waiting, an extension that was seen but is not connecting, and connected', () => {
    expect(connectionState({ ...base, browsers: [], registered: [] })).toBe('no-browser');
    expect(connectionState(base)).toBe('waiting');
    expect(connectionState({ ...base, extensionSeen: true })).toBe('not-connecting');
    expect(connectionState({ ...base, extensionSeen: true, connected: true })).toBe('connected');
    expect(connectionState({ ...base, disconnectedByOwner: true })).toBe('disconnected');
    expect(connectionState({ ...base, error: 'The bridge could not start.' })).toBe('error');
  });

  it('names the browsers Nod registered with, or the ones it found', () => {
    expect(checkedBrowsers(base)).toEqual(['Microsoft Edge']);
    expect(checkedBrowsers({ ...base, registered: [] })).toEqual([
      'Google Chrome',
      'Microsoft Edge',
    ]);
    expect(listNames(['Google Chrome', 'Brave', 'Microsoft Edge'])).toBe(
      'Google Chrome, Brave and Microsoft Edge',
    );
    expect(listNames(['Brave'])).toBe('Brave');
  });
});
