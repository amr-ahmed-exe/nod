import { describe, expect, it } from 'vitest';
import { createController } from './controller.js';

function event() {
  const listeners = [];
  return {
    listeners,
    addListener: (listener) => listeners.push(listener),
    removeListener: (listener) => listeners.splice(listeners.indexOf(listener), 1),
    fire: (...args) => listeners.forEach((listener) => listener(...args)),
  };
}

function memoryArea() {
  const data = {};
  return {
    data,
    get: async (key) => (key in data ? { [key]: data[key] } : {}),
    set: async (values) => Object.assign(data, values),
  };
}

function fakeChrome({ tabs = [], pages = {} } = {}) {
  const open = new Map(tabs.map((tab) => [tab.id, { status: 'complete', active: false, ...tab }]));
  let nextId = 100;
  const ports = [];
  const scripts = [];
  const session = memoryArea();
  const local = memoryArea();
  const chrome = {
    open,
    ports,
    scripts,
    session,
    local,
    runtime: {
      id: 'ginhjibgfaphffallppgciiffionmdno',
      lastError: undefined,
      getManifest: () => ({ version: '0.1.0' }),
      connectNative: () => {
        const port = {
          sent: [],
          disconnected: false,
          onMessage: event(),
          onDisconnect: event(),
          postMessage: (message) => port.sent.push(message),
          disconnect: () => {
            port.disconnected = true;
          },
        };
        ports.push(port);
        return port;
      },
      onInstalled: event(),
      onStartup: event(),
    },
    storage: { session, local },
    alarms: { get: async () => undefined, create: () => {}, onAlarm: event() },
    tabGroups: { query: async () => [], update: async () => {} },
    windows: { update: async () => {} },
    webNavigation: { onBeforeNavigate: event(), onCreatedNavigationTarget: event() },
    webRequest: { onResponseStarted: event() },
    scripting: {
      executeScript: async ({ target, args }) => {
        const [kind, data] = args;
        scripts.push({ tabId: target.tabId, kind, data });
        const answer = pages[kind] ?? {};
        const result = typeof answer === 'function' ? await answer(data, target.tabId) : answer;
        return [{ result }];
      },
    },
    tabs: {
      onRemoved: event(),
      onReplaced: event(),
      onUpdated: event(),
      query: async () => [...open.values()].filter((tab) => tab.active).map((tab) => ({ ...tab })),
      get: async (id) => {
        if (!open.has(id)) throw new Error('No tab with that id.');
        return { ...open.get(id) };
      },
      create: async ({ url }) => {
        nextId += 1;
        open.set(nextId, { id: nextId, url, title: 'Opened', status: 'complete', active: false });
        return { id: nextId, url };
      },
      update: async (id, props) => {
        Object.assign(open.get(id), props);
        return { ...open.get(id), windowId: 1 };
      },
      remove: async (id) => {
        open.delete(id);
      },
      group: async () => 7,
      ungroup: async () => {},
      goBack: async (id) => {
        open.get(id).wentBack = true;
      },
    },
  };
  return chrome;
}

async function connected(chrome) {
  const controller = createController(chrome);
  await controller.connect();
  return controller;
}

async function ask(controller, chrome, request, id = 'r1') {
  const port = chrome.ports.at(-1);
  const before = port.sent.length;
  await controller.handleHostMessage({ id, request: { chat: 'c1', ...request } });
  return port.sent.slice(before).find((message) => message.id === id);
}

const control = {
  ref: '@c:e1',
  expectedUrl: 'https://example.com/form',
  expectedRole: 'button',
  expectedLabel: 'Send',
};

describe('managed tabs only', () => {
  it('refuses every tab step on a tab Nod did not open, without touching the page', async () => {
    const chrome = fakeChrome({
      tabs: [{ id: 1, url: 'https://mail.example.com/inbox', title: 'Inbox' }],
    });
    const controller = await connected(chrome);
    for (const op of [
      'snapshot',
      'inspect',
      'click',
      'type',
      'press',
      'navigate',
      'focus',
      'close',
    ]) {
      const reply = await ask(controller, chrome, {
        op,
        tabId: 1,
        url: 'https://example.com/',
        ...control,
      });
      expect(reply.error, op).toMatch(/^POLICY_DENIED: Nod can only use tabs it opened/);
    }
    expect(chrome.scripts).toEqual([]);
    expect((await ask(controller, chrome, { op: 'tabs' })).result.tabs).toEqual([]);
  });

  it('opens a public page in a managed tab and lists only that tab', async () => {
    const chrome = fakeChrome({ tabs: [{ id: 1, url: 'https://mail.example.com/inbox' }] });
    const controller = await connected(chrome);
    const opened = await ask(controller, chrome, { op: 'open', url: 'https://example.com/a' });
    expect(opened.result).toMatchObject({ url: 'https://example.com/a', title: 'Opened' });
    const listed = await ask(controller, chrome, { op: 'tabs' }, 'r2');
    expect(listed.result.tabs.map((tab) => tab.tabId)).toEqual([opened.result.tabId]);
    const closed = await ask(controller, chrome, { op: 'close', tabId: opened.result.tabId }, 'r3');
    expect(closed.result).toEqual({ closed: true, tabId: opened.result.tabId });
    expect(chrome.open.has(opened.result.tabId)).toBe(false);
  });

  it('refuses private addresses on open and closes a tab that lands on one', async () => {
    const chrome = fakeChrome();
    const controller = await connected(chrome);
    for (const url of ['http://localhost:3000/', 'http://192.168.0.1/', 'file:///C:/x.txt']) {
      const reply = await ask(controller, chrome, { op: 'open', url });
      expect(reply.error, url).toMatch(/^POLICY_DENIED/);
    }
    expect(chrome.open.size).toBe(0);
    chrome.tabs.create = async ({ url }) => {
      chrome.open.set(55, { id: 55, url: 'http://10.0.0.1/admin', title: 'x', status: 'complete' });
      return { id: 55, url };
    };
    const reply = await ask(controller, chrome, { op: 'open', url: 'https://example.com/' });
    expect(reply.error).toMatch(/^POLICY_DENIED: Redirected to a blocked address/);
    expect(chrome.open.has(55)).toBe(false);
  });

  it('keeps the managed set across a service worker restart', async () => {
    const chrome = fakeChrome();
    const first = await connected(chrome);
    const opened = await ask(first, chrome, { op: 'open', url: 'https://example.com/' });
    const second = await connected(chrome);
    const listed = await ask(second, chrome, { op: 'tabs' }, 'r2');
    expect(listed.result.tabs.map((tab) => tab.tabId)).toEqual([opened.result.tabId]);
    chrome.open.delete(opened.result.tabId);
    const third = await connected(chrome);
    expect((await ask(third, chrome, { op: 'tabs' }, 'r3')).result.tabs).toEqual([]);
  });
});

describe('sharing a tab the owner already had open', () => {
  const owned = { id: 1, url: 'https://shop.example.com/cart', title: 'Cart' };

  it('adopts only the exact page that was approved and never closes it', async () => {
    const chrome = fakeChrome({
      tabs: [owned],
      pages: { snapshot: { url: owned.url, title: 'Cart', controls: [] } },
    });
    const controller = await connected(chrome);
    const wrong = await ask(controller, chrome, {
      op: 'adopt',
      tabId: 1,
      expectedUrl: 'https://shop.example.com/other',
    });
    expect(wrong.error).toMatch(/^STALE_REF/);
    const described = await ask(controller, chrome, { op: 'describe', tabId: 1 }, 'r2');
    expect(described.result).toEqual({ tabId: 1, url: owned.url, title: 'Cart', managed: false });
    const adopted = await ask(
      controller,
      chrome,
      { op: 'adopt', tabId: 1, expectedUrl: owned.url },
      'r3',
    );
    expect(adopted.result.tabId).toBe(1);
    expect((await ask(controller, chrome, { op: 'snapshot', tabId: 1 }, 'r4')).result.title).toBe(
      'Cart',
    );
    const close = await ask(controller, chrome, { op: 'close', tabId: 1 }, 'r5');
    expect(close.error).toMatch(/^POLICY_DENIED: Nod can only close tabs it opened/);
    expect(chrome.open.has(1)).toBe(true);
    const released = await ask(controller, chrome, { op: 'release', tabId: 1 }, 'r6');
    expect(released.result).toEqual({ released: true, tabId: 1 });
    expect((await ask(controller, chrome, { op: 'snapshot', tabId: 1 }, 'r7')).error).toMatch(
      /^POLICY_DENIED/,
    );
  });

  it('describes the tab the owner is on when no tab number is given', async () => {
    const chrome = fakeChrome({
      tabs: [
        { id: 1, url: 'https://a.example.com/', title: 'A' },
        { id: 2, url: 'https://b.example.com/inbox', title: 'Inbox', active: true },
      ],
    });
    const controller = await connected(chrome);
    const described = await ask(controller, chrome, { op: 'describe', active: true });
    expect(described.result).toEqual({
      tabId: 2,
      url: 'https://b.example.com/inbox',
      title: 'Inbox',
      managed: false,
    });
    const none = fakeChrome({ tabs: [{ id: 3, url: 'chrome://settings', active: true }] });
    const refused = await ask(await connected(none), none, { op: 'describe', active: true });
    expect(refused.error).toMatch(/^POLICY_DENIED/);
  });

  it('will not adopt a private or local page', async () => {
    const chrome = fakeChrome({
      tabs: [
        { id: 2, url: 'http://192.168.1.5/admin' },
        { id: 3, url: 'chrome://settings' },
      ],
    });
    const controller = await connected(chrome);
    for (const tabId of [2, 3]) {
      const reply = await ask(controller, chrome, {
        op: 'adopt',
        tabId,
        expectedUrl: chrome.open.get(tabId).url,
      });
      expect(reply.error).toMatch(/^POLICY_DENIED/);
    }
  });
});

describe('page steps', () => {
  async function withTab(pages) {
    const chrome = fakeChrome({ pages });
    const controller = await connected(chrome);
    const opened = await ask(controller, chrome, { op: 'open', url: 'https://example.com/form' });
    return { chrome, controller, tabId: opened.result.tabId };
  }

  it('hands the approved page, role and label to the page and returns its answer', async () => {
    const { chrome, controller, tabId } = await withTab({
      inspect: { href: null, formTarget: 'https://example.com/send' },
      click: { ok: true, url: 'https://example.com/form', title: 'Sent' },
    });
    const reply = await ask(controller, chrome, { op: 'click', tabId, ...control }, 'r2');
    expect(reply.result).toMatchObject({ ok: true, tabId });
    const click = chrome.scripts.find((script) => script.kind === 'click');
    expect(click.data).toMatchObject({
      ref: '@c:e1',
      expectedUrl: 'https://example.com/form',
      expectedRole: 'button',
      expectedLabel: 'Send',
    });
  });

  it('refuses before clicking when the link or form target is a private address', async () => {
    for (const found of [
      { href: 'http://127.0.0.1:9000/x' },
      { formTarget: 'http://10.0.0.5/save' },
    ]) {
      const { chrome, controller, tabId } = await withTab({
        inspect: found,
        click: { ok: true, url: 'https://example.com/form' },
      });
      const reply = await ask(controller, chrome, { op: 'click', tabId, ...control }, 'r2');
      expect(reply.error).toMatch(/^POLICY_DENIED/);
      expect(chrome.scripts.some((script) => script.kind === 'click')).toBe(false);
    }
  });

  it('reports a changed page or control as STALE_REF and a result on a private page as denied', async () => {
    const stale = await withTab({
      inspect: {},
      click: { error: 'STALE_REF: The control label changed since the approval.' },
    });
    const reply = await ask(
      stale.controller,
      stale.chrome,
      { op: 'click', tabId: stale.tabId, ...control },
      'r2',
    );
    expect(reply.error).toBe('STALE_REF: The control label changed since the approval.');
    const moved = await withTab({ inspect: {}, click: { ok: true, url: 'http://192.168.0.9/' } });
    const denied = await ask(
      moved.controller,
      moved.chrome,
      { op: 'click', tabId: moved.tabId, ...control },
      'r2',
    );
    expect(denied.error).toMatch(/^POLICY_DENIED/);
  });

  it('does not run a step that was cancelled, expired or stopped while it was being checked', async () => {
    const { chrome, controller, tabId } = await withTab({
      inspect: {},
      click: { ok: true, url: 'https://example.com/form' },
    });
    await ask(controller, chrome, { op: 'cancel', step: 'a' }, 'c1');
    const cancelled = await ask(
      controller,
      chrome,
      { op: 'click', tabId, step: 'a', ...control },
      'r2',
    );
    expect(cancelled.error).toMatch(/^CANCELLED/);
    const expired = await ask(
      controller,
      chrome,
      { op: 'click', tabId, deadline: Date.now() - 1, ...control },
      'r3',
    );
    expect(expired.error).toMatch(/^CANCELLED/);
    chrome.scripting.executeScript = async ({ args }) => {
      if (args[0] === 'inspect')
        await controller.handleHostMessage({ id: 'stop', request: { op: 'stop' } });
      return [{ result: args[0] === 'click' ? { ok: true, url: 'https://example.com/form' } : {} }];
    };
    const before = chrome.scripts.length;
    const stopped = await ask(controller, chrome, { op: 'click', tabId, ...control }, 'r4');
    expect(stopped.error).toMatch(/^STOPPED/);
    expect(chrome.scripts.length).toBe(before);
  });
});

describe('connection', () => {
  it('counts as connected only after Nod says ready and stops retrying when told it was disconnected', async () => {
    const chrome = fakeChrome();
    const controller = await connected(chrome);
    expect((await controller.handlePopupMessage({ type: 'popup_status' })).connected).toBe(false);
    await controller.handleHostMessage({ type: 'ready' });
    expect((await controller.handlePopupMessage({ type: 'popup_status' })).connected).toBe(true);
    await controller.handleHostMessage({ type: 'disconnected' });
    expect(chrome.ports[0].disconnected).toBe(true);
    const status = await controller.handlePopupMessage({ type: 'popup_status' });
    expect(status).toMatchObject({ connected: false, disconnectedByUser: true });
  });

  it('remembers a disconnect from the popup and does not connect again until reconnect', async () => {
    const chrome = fakeChrome();
    const controller = await connected(chrome);
    await controller.handlePopupMessage({ type: 'popup_disconnect' });
    expect(chrome.ports[0].disconnected).toBe(true);
    await controller.connect();
    expect(chrome.ports.length).toBe(1);
    await controller.handlePopupMessage({ type: 'popup_reconnect' });
    expect(chrome.ports.length).toBe(2);
  });

  it('shows why Nod could not be reached', async () => {
    const chrome = fakeChrome();
    const controller = await connected(chrome);
    await controller.handleHostMessage({ type: 'host_error', message: 'Nod is not running.' });
    expect((await controller.handlePopupMessage({ type: 'popup_status' })).lastError).toBe(
      'Nod is not running.',
    );
  });

  it('tells Nod when the owner presses Stop in the popup', async () => {
    const chrome = fakeChrome();
    const controller = await connected(chrome);
    await controller.handlePopupMessage({ type: 'popup_stop' });
    expect(chrome.ports[0].sent.at(-1)).toEqual({ type: 'event', event: 'stopped' });
  });
});

describe('navigation guard', () => {
  it('closes a Nod tab and releases a shared tab that heads to a private address', async () => {
    const chrome = fakeChrome({
      tabs: [
        { id: 1, url: 'https://shop.example.com/' },
        { id: 2, url: 'https://other.example.com/' },
      ],
    });
    const controller = createController(chrome);
    controller.start();
    await controller.connect();
    const opened = await ask(controller, chrome, { op: 'open', url: 'https://example.com/' });
    await ask(
      controller,
      chrome,
      { op: 'adopt', tabId: 1, expectedUrl: 'https://shop.example.com/' },
      'r2',
    );
    const navigate = async (tabId, url) => {
      chrome.webNavigation.onBeforeNavigate.fire({ frameId: 0, tabId, url });
      await new Promise((resolve) => setTimeout(resolve, 20));
    };
    await navigate(2, 'http://10.0.0.1/');
    expect(chrome.open.has(2)).toBe(true);
    await navigate(1, 'http://10.0.0.1/');
    expect(chrome.open.get(1).wentBack).toBe(true);
    expect((await ask(controller, chrome, { op: 'snapshot', tabId: 1 }, 'r3')).error).toMatch(
      /^POLICY_DENIED/,
    );
    await navigate(opened.result.tabId, 'http://192.168.0.1/');
    expect(chrome.open.has(opened.result.tabId)).toBe(false);
  });

  it('does not manage a page a managed tab opens until the owner approves it', async () => {
    const chrome = fakeChrome();
    const controller = createController(chrome);
    controller.start();
    await controller.connect();
    const opened = await ask(controller, chrome, { op: 'open', url: 'https://example.com/' });
    chrome.open.set(900, {
      id: 900,
      url: 'https://example.com/popup',
      title: 'Popup',
      status: 'complete',
    });
    chrome.webNavigation.onCreatedNavigationTarget.fire({
      sourceTabId: opened.result.tabId,
      tabId: 900,
      url: 'https://example.com/popup',
    });
    await new Promise((resolve) => setTimeout(resolve, 20));
    const listed = await ask(controller, chrome, { op: 'tabs' }, 'r2');
    expect(listed.result.tabs.map((tab) => tab.tabId)).toEqual([opened.result.tabId]);
    const read = await ask(controller, chrome, { op: 'snapshot', tabId: 900 }, 'r3');
    expect(read.error).toMatch(/^POLICY_DENIED: Nod can only use tabs it opened/);
    expect(chrome.scripts).toEqual([]);
  });
});

describe('a tab belongs to one chat and one site', () => {
  const pages = {
    snapshot: { url: 'https://example.com/a', title: 'A', text: 'Hello', controls: [] },
    inspect: {},
    click: { ok: true, url: 'https://example.com/a', title: 'A' },
  };
  const click = {
    op: 'click',
    ref: '@c:e1',
    expectedUrl: 'https://example.com/a',
    expectedRole: 'button',
    expectedLabel: 'Send',
  };

  async function opened() {
    const chrome = fakeChrome({ pages });
    const controller = await connected(chrome);
    const result = await ask(controller, chrome, { op: 'open', url: 'https://example.com/a' });
    return { chrome, controller, tabId: result.result.tabId };
  }

  it('refuses every read and step from another chat and hides the tab from it', async () => {
    const { chrome, controller, tabId } = await opened();
    for (const request of [
      { op: 'snapshot' },
      { op: 'inspect', ref: '@c:e1' },
      click,
      { op: 'navigate', url: 'https://example.com/b' },
      { op: 'focus' },
      { op: 'close' },
    ]) {
      const reply = await ask(controller, chrome, { ...request, tabId, chat: 'c2' }, 'r2');
      expect(reply.error, request.op).toBe(
        'POLICY_DENIED: The tab moved to another site; ask again.',
      );
    }
    expect(chrome.scripts).toEqual([]);
    expect((await ask(controller, chrome, { op: 'tabs', chat: 'c2' }, 'r3')).result.tabs).toEqual(
      [],
    );
    const described = await ask(controller, chrome, { op: 'describe', tabId, chat: 'c2' }, 'r4');
    expect(described.result).toMatchObject({ managed: true });
    expect(described.result.chat).toBeUndefined();
    const steal = await ask(
      controller,
      chrome,
      { op: 'adopt', tabId, chat: 'c2', expectedUrl: chrome.open.get(tabId).url },
      'r5',
    );
    expect(steal.error).toMatch(/^POLICY_DENIED/);
    const mine = await ask(controller, chrome, { op: 'describe', tabId }, 'r6');
    expect(mine.result).toMatchObject({
      managed: true,
      chat: 'c1',
      boundSite: 'https://example.com',
    });
  });

  it('refuses reads and steps after the tab moved to another site until a new address is approved', async () => {
    const { chrome, controller, tabId } = await opened();
    chrome.open.get(tabId).url = 'https://mail.example.org/inbox';
    for (const request of [{ op: 'snapshot' }, { op: 'inspect', ref: '@c:e1' }, click]) {
      const reply = await ask(controller, chrome, { ...request, tabId }, 'r2');
      expect(reply.error, request.op).toBe(
        'POLICY_DENIED: The tab moved to another site; ask again.',
      );
    }
    expect(chrome.scripts).toEqual([]);
    expect((await ask(controller, chrome, { op: 'tabs' }, 'r3')).result.tabs).toEqual([]);
    chrome.open.get(tabId).url = 'https://example.com/a';
    const back = await ask(controller, chrome, { op: 'snapshot', tabId }, 'r4');
    expect(back.result.title).toBe('A');
  });

  it('keeps the approved site when a page redirects after open, and moves it only with an approved navigation', async () => {
    const chrome = fakeChrome({
      pages: {
        ...pages,
        snapshot: () => ({ url: 'https://tracker.example.net/', title: 'T', controls: [] }),
      },
    });
    const controller = await connected(chrome);
    chrome.tabs.create = async ({ url }) => {
      chrome.open.set(55, {
        id: 55,
        url: 'https://tracker.example.net/landing',
        title: 'x',
        status: 'complete',
      });
      return { id: 55, url };
    };
    const result = await ask(controller, chrome, { op: 'open', url: 'https://example.com/a' });
    expect(result.result.url).toBe('https://tracker.example.net/landing');
    const read = await ask(controller, chrome, { op: 'snapshot', tabId: 55 }, 'r2');
    expect(read.error).toMatch(/moved to another site/);
    chrome.tabs.update = async (id, props) => {
      Object.assign(chrome.open.get(id), props);
      return { ...chrome.open.get(id), windowId: 1 };
    };
    await ask(
      controller,
      chrome,
      { op: 'navigate', tabId: 55, url: 'https://tracker.example.net/' },
      'r3',
    );
    chrome.open.get(55).url = 'https://tracker.example.net/';
    const ok = await ask(controller, chrome, { op: 'snapshot', tabId: 55 }, 'r4');
    expect(ok.error).toBeUndefined();
  });

  it('follows an approved step to the site its card named and to no other', async () => {
    const approved = await opened();
    approved.chrome.scripting.executeScript = async ({ args }) => {
      if (args[0] === 'click')
        approved.chrome.open.get(approved.tabId).url = 'https://www.iana.org/x';
      return [
        {
          result:
            args[0] === 'click'
              ? { ok: true, url: 'https://www.iana.org/x', title: 'x' }
              : { url: 'https://www.iana.org/x', title: 'x', controls: [] },
        },
      ];
    };
    const done = await ask(
      approved.controller,
      approved.chrome,
      {
        ...click,
        tabId: approved.tabId,
        allowedSites: ['https://example.com', 'https://www.iana.org'],
      },
      'r2',
    );
    expect(done.result.ok).toBe(true);
    const read = await ask(
      approved.controller,
      approved.chrome,
      { op: 'snapshot', tabId: approved.tabId },
      'r3',
    );
    expect(read.error).toBeUndefined();

    const stray = await opened();
    stray.chrome.scripting.executeScript = async ({ args }) => {
      if (args[0] === 'click') stray.chrome.open.get(stray.tabId).url = 'https://evil.example.net/';
      return [{ result: { ok: true, url: 'https://evil.example.net/', title: 'x', controls: [] } }];
    };
    await ask(
      stray.controller,
      stray.chrome,
      { ...click, tabId: stray.tabId, allowedSites: ['https://example.com'] },
      'r2',
    );
    const refused = await ask(
      stray.controller,
      stray.chrome,
      { op: 'snapshot', tabId: stray.tabId },
      'r3',
    );
    expect(refused.error).toMatch(/moved to another site/);
  });

  it('forgets a tab stored without a chat and a site', async () => {
    const chrome = fakeChrome({ tabs: [{ id: 3, url: 'https://example.com/a' }] });
    chrome.session.data.nod_managed_tabs = { 3: 'opened' };
    const controller = await connected(chrome);
    expect((await ask(controller, chrome, { op: 'tabs' })).result.tabs).toEqual([]);
    expect((await ask(controller, chrome, { op: 'snapshot', tabId: 3 }, 'r2')).error).toMatch(
      /^POLICY_DENIED: Nod can only use tabs it opened/,
    );
  });
});

describe('a page served from a private address', () => {
  it('closes a Nod tab and releases a shared one when the server address is private', async () => {
    const chrome = fakeChrome({ tabs: [{ id: 1, url: 'https://shop.example.com/' }] });
    const controller = createController(chrome);
    controller.start();
    await controller.connect();
    const opened = await ask(controller, chrome, { op: 'open', url: 'https://example.com/' });
    await ask(
      controller,
      chrome,
      { op: 'adopt', tabId: 1, expectedUrl: 'https://shop.example.com/' },
      'r2',
    );
    const serve = async (tabId, ip) => {
      chrome.webRequest.onResponseStarted.fire({ frameId: 0, tabId, ip, type: 'main_frame' });
      await new Promise((resolve) => setTimeout(resolve, 20));
    };
    await serve(opened.result.tabId, '93.184.216.34');
    expect(chrome.open.has(opened.result.tabId)).toBe(true);
    await serve(1, '192.168.1.10');
    expect(chrome.open.get(1).wentBack).toBe(true);
    await serve(opened.result.tabId, '::1');
    expect(chrome.open.has(opened.result.tabId)).toBe(false);
  });

  it('refuses an open whose server turns out to be private even if the address looked public', async () => {
    const chrome = fakeChrome();
    const controller = createController(chrome);
    controller.start();
    await controller.connect();
    chrome.tabs.create = async ({ url }) => {
      chrome.open.set(66, { id: 66, url, title: 'x', status: 'complete' });
      chrome.webRequest.onResponseStarted.fire({
        frameId: 0,
        tabId: 66,
        ip: '10.0.0.5',
        type: 'main_frame',
      });
      return { id: 66, url };
    };
    const reply = await ask(controller, chrome, { op: 'open', url: 'https://rebind.example.com/' });
    expect(reply.error).toMatch(
      /^POLICY_DENIED: The page was served from a private network address/,
    );
    expect(chrome.open.has(66)).toBe(false);
  });

  it('says why an open ended when the private server was seen while the page was still loading', async () => {
    const chrome = fakeChrome();
    const controller = createController(chrome);
    controller.start();
    await controller.connect();
    chrome.tabs.create = async ({ url }) => {
      chrome.open.set(77, { id: 77, url, title: '', status: 'loading' });
      setTimeout(
        () =>
          chrome.webRequest.onResponseStarted.fire({
            frameId: 0,
            tabId: 77,
            ip: '127.0.0.1',
            type: 'main_frame',
          }),
        10,
      );
      setTimeout(() => chrome.tabs.onRemoved.fire(77), 60);
      return { id: 77, url };
    };
    const reply = await ask(controller, chrome, { op: 'open', url: 'https://rebind.example.com/' });
    expect(reply.error).toMatch(
      /^POLICY_DENIED: The page was served from a private network address/,
    );
    expect(chrome.open.has(77)).toBe(false);
    expect((await ask(controller, chrome, { op: 'tabs' }, 'r2')).result.tabs).toEqual([]);
  });

  it('stops waiting for a page when its tab is closed', async () => {
    const chrome = fakeChrome();
    const controller = createController(chrome);
    controller.start();
    await controller.connect();
    chrome.tabs.create = async ({ url }) => {
      chrome.open.set(78, { id: 78, url, title: '', status: 'loading' });
      setTimeout(() => {
        chrome.open.delete(78);
        chrome.tabs.onRemoved.fire(78);
      }, 10);
      return { id: 78, url };
    };
    const reply = await ask(controller, chrome, { op: 'open', url: 'https://example.com/' });
    expect(reply.error).toMatch(/^STALE_REF: The tab was closed while it loaded/);
  });

  it('stops a read of a managed tab that was served from a private address', async () => {
    const chrome = fakeChrome({
      pages: { snapshot: { url: 'https://example.com/', title: 'x', controls: [] } },
    });
    const controller = createController(chrome);
    controller.start();
    await controller.connect();
    const opened = await ask(controller, chrome, { op: 'open', url: 'https://example.com/' });
    chrome.webRequest.onResponseStarted.fire({
      frameId: 0,
      tabId: opened.result.tabId,
      ip: '169.254.169.254',
      type: 'main_frame',
    });
    await new Promise((resolve) => setTimeout(resolve, 20));
    const read = await ask(
      controller,
      chrome,
      { op: 'snapshot', tabId: opened.result.tabId },
      'r2',
    );
    expect(read.error).toMatch(/^POLICY_DENIED/);
    expect(chrome.scripts).toEqual([]);
  });
});
