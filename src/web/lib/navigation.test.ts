import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  backTo,
  goToList,
  guardNavigation,
  leaveSettings,
  navigate,
  seedChatList,
} from './navigation';
import { switchTab } from './phone-tabs';

const bot = '/bot/11111111-2222-4333-8444-555555555555';

function installBrowser(start: string, phone = true) {
  const entries = [{ state: null as unknown, url: start }];
  let index = 0;
  const history = {
    get length() {
      return entries.length;
    },
    get state() {
      return entries[index]!.state;
    },
    pushState(state: unknown, _title: string, url: string) {
      entries.splice(index + 1);
      entries.push({ state, url });
      index = entries.length - 1;
    },
    replaceState(state: unknown, _title: string, url?: string) {
      entries[index] = { state, url: url ?? entries[index]!.url };
    },
    back() {
      index = Math.max(0, index - 1);
    },
  };
  const storage = new Map<string, string>();
  vi.stubGlobal(
    'PopStateEvent',
    class {
      type = 'popstate';
    },
  );
  vi.stubGlobal('window', {
    history,
    location: {
      get pathname() {
        return entries[index]!.url.split(/[?#]/)[0];
      },
      get search() {
        return '';
      },
      get hash() {
        return '';
      },
    },
    matchMedia: () => ({ matches: phone }),
    sessionStorage: {
      getItem: (key: string) => storage.get(key) ?? null,
      setItem: (key: string, value: string) => storage.set(key, value),
    },
    dispatchEvent: () => true,
    addEventListener() {},
    removeEventListener() {},
  });
  return { paths: () => entries.map((entry) => entry.url), at: () => entries[index]!.url };
}

afterEach(() => vi.unstubAllGlobals());

describe('phone navigation', () => {
  let browser: ReturnType<typeof installBrowser>;
  beforeEach(() => {
    browser = installBrowser('/');
  });

  it('starts a launch on the chat list once per session', () => {
    seedChatList();
    expect(browser.paths()).toEqual(['/chats']);
    navigate('/');
    seedChatList();
    expect(browser.at()).toBe('/');
  });

  it('leaves wide windows alone', () => {
    browser = installBrowser('/', false);
    seedChatList();
    expect(browser.paths()).toEqual(['/']);
  });

  it('returns to the list by going back when the chat was opened from it', () => {
    seedChatList();
    navigate(bot);
    goToList();
    expect(browser.at()).toBe('/chats');
    expect(browser.paths()).toEqual(['/chats', bot]);
  });

  it('replaces a chat that was opened from somewhere else with the list', () => {
    browser = installBrowser('/apps');
    navigate(bot);
    goToList();
    expect(browser.paths()).toEqual(['/apps', '/chats']);
  });

  it('keeps the list one step from leaving as the bottom bar switches places', () => {
    seedChatList();
    switchTab('/artifacts');
    switchTab('/apps');
    expect(browser.paths()).toEqual(['/chats', '/apps']);
    switchTab('/chats');
    expect(browser.at()).toBe('/chats');
  });

  it('asks a guard before the bottom bar or the back arrow replaces its page', () => {
    seedChatList();
    switchTab('/artifacts');
    const leave: Array<() => void> = [];
    const stop = guardNavigation((_, proceed) => {
      leave.push(proceed);
      return false;
    });
    switchTab('/apps');
    expect(browser.at()).toBe('/artifacts');
    backTo('/settings');
    expect(browser.at()).toBe('/artifacts');
    leave[0]!();
    expect(browser.paths()).toEqual(['/chats', '/apps']);
    stop();
  });

  it('returns from a section to the settings list and closes to where it opened', () => {
    browser = installBrowser('/apps');
    navigate('/settings');
    navigate('/settings/models');
    backTo('/settings');
    expect(browser.at()).toBe('/settings');
    leaveSettings('/apps');
    expect(browser.at()).toBe('/apps');
    expect(browser.paths()).toEqual(['/apps', '/settings', '/settings/models']);
  });

  it('puts the list under a section that was opened directly', () => {
    browser = installBrowser('/apps');
    navigate('/settings/models');
    backTo('/settings');
    expect(browser.paths()).toEqual(['/apps', '/settings']);
    leaveSettings('/apps');
    expect(browser.at()).toBe('/apps');
  });
});
