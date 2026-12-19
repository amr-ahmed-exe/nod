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
  await controller.handleHostMessage({ id, request });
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

  it('manages a page a managed tab opens, so the guard covers it too', async () => {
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
    expect(listed.result.tabs.map((tab) => tab.tabId).sort()).toEqual(
      [opened.result.tabId, 900].sort(),
    );
  });
});
