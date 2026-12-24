import { mkdir, mkdtemp, readFile, readdir, rm, writeFile } from 'node:fs/promises';
import { hostname, tmpdir } from 'node:os';
import { join } from 'node:path';
import { spawn } from 'node:child_process';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { browserProfileKey, createAgentBrowserComputer } from './index.ts';
import type { watchBrowser } from './browser-watch.ts';
import { DaemonCommandError } from './screens.ts';

const lock = vi.hoisted(() => ({ target: '' }));
const reading = vi.hoisted(() => ({
  snapshot: undefined as ((selector?: string) => Record<string, unknown>) | undefined,
}));
const focus = vi.hoisted(() => ({
  dialog: undefined as string | undefined,
  control: undefined as
    { identity: { backendNodeId: number }; controls: { role: string; name: string }[] } | undefined,
}));

vi.mock('./devtools.ts', async (importOriginal) => ({
  ...(await importOriginal<typeof import('./devtools.ts')>()),
  openDevtools: async () => ({ target: async () => focus.control, close: () => {} }),
}));

vi.mock('node:fs/promises', async (importOriginal) => {
  const actual = await importOriginal<typeof import('node:fs/promises')>();
  return {
    ...actual,
    readlink: ((path: string, ...rest: unknown[]) =>
      String(path).endsWith('SingletonLock') && lock.target
        ? Promise.resolve(lock.target)
        : (actual.readlink as (...args: unknown[]) => Promise<string>)(
            path,
            ...rest,
          )) as typeof actual.readlink,
  };
});

const cdpUrl = 'ws://127.0.0.1:9222/devtools/browser/owner';
const page = 'https://example.com/';

type Watch = Awaited<ReturnType<typeof watchBrowser>>;

async function harness(options: { failAttach?: string; publicOnly?: boolean } = {}) {
  const root = await mkdtemp(join(tmpdir(), 'nod-owner-'));
  const socketDir = join(root, 'sockets');
  await mkdir(socketDir);
  const runs: string[][] = [];
  const daemon: Array<{ socket: string; request: Record<string, unknown> }> = [];
  const tabs = new Map<string, string[]>();
  const closed: string[] = [];
  let windows = 0;
  let changed = () => {};
  let attachFailures = options.failAttach ? 1 : 0;
  let failure = options.failAttach;
  let crashed = false;
  const option = (args: string[], name: string) => args[args.indexOf(name) + 1] ?? '';
  const reply = (data: Record<string, unknown> = {}) => ({
    stdout: JSON.stringify({ success: true, data }),
    stderr: '',
    exitCode: 0,
  });
  const run = async (_executable: string, args: string[]) => {
    runs.push(args);
    const session = option(args, '--session');
    if (args.includes('--all')) return reply();
    if (args.includes('info'))
      return reply({
        active: true,
        namespace: option(args, '--namespace'),
        session,
        socketDir,
      });
    if (args.includes('cdp-url')) return reply({ cdpUrl });
    if (args.includes('--cdp')) {
      if (attachFailures) {
        attachFailures -= 1;
        return {
          stdout: JSON.stringify({ success: false, error: failure }),
          stderr: '',
          exitCode: 1,
        };
      }
      const target = JSON.parse(await readFile(join(socketDir, `${session}.target`), 'utf8'));
      tabs.set(target.targetId, [target.targetId]);
      return reply({ targetId: target.targetId });
    }
    return reply();
  };
  const sessions = new Map<string, string>();
  const daemonCommand = async (socket: string, request: Record<string, unknown>) => {
    daemon.push({ socket, request });
    if (request.action === 'snapshot' && reading.snapshot)
      return reading.snapshot(request.selector as string | undefined);
    if (request.action === 'dialog')
      return focus.dialog
        ? { hasDialog: true, type: 'confirm', message: focus.dialog }
        : { hasDialog: false };
    if (request.action === 'url') return { url: page };
    if (request.action === 'cdp_url') return { cdpUrl };
    if (request.action === 'tab_list')
      return {
        tabs: [...tabs.values()].flat().map((id) => ({
          tabId: `t-${id}`,
          targetId: id,
          active: sessions.get(socket) === id,
          url: page,
        })),
      };
    if (request.action === 'tab_switch') sessions.set(socket, String(request.tabId));
    return {};
  };
  const watch = async (watchOptions: { changed?: () => void }): Promise<Watch> => {
    changed = watchOptions.changed ?? changed;
    return {
      open: () => true,
      close: () => {},
      tabs: (rootTab: string) => tabs.get(rootTab) ?? [],
      openTabs: async (rootTab: string) => (crashed ? [] : (tabs.get(rootTab) ?? [])),
      closeTab: async (tab: string) => {
        closed.push(tab);
        return {};
      },
      newWindow: async () => `W${(windows += 1)}`,
    } as Watch;
  };
  const computer = createAgentBrowserComputer({
    dataRoot: root,
    executable: '/bin/agent-browser',
    run: run as never,
    daemonCommand: daemonCommand as never,
    watch: watch as never,
    viewport: { width: 1440, height: 900 },
    privateNetwork: !options.publicOnly,
  });
  return {
    root,
    socketDir,
    runs,
    daemon,
    tabs,
    closed,
    computer,
    changed: () => changed(),
    crash: (reason?: string) => {
      crashed = true;
      if (reason) {
        failure = reason;
        attachFailures = 1;
      } else tabs.clear();
    },
    recover: () => {
      crashed = false;
    },
    switches: () => daemon.filter(({ request }) => request.action === 'tab_switch'),
    clear: () => rm(root, { recursive: true, force: true }),
  };
}

const cleanups: Array<() => Promise<unknown>> = [];
afterEach(async () => {
  for (const cleanup of cleanups.splice(0)) await cleanup();
  focus.control = undefined;
  focus.dialog = undefined;
  reading.snapshot = undefined;
});

async function ready(options?: Parameters<typeof harness>[0]) {
  const value = await harness(options);
  cleanups.push(async () => {
    await value.computer.dispose().catch(() => {});
    await value.clear();
  });
  return value;
}

describe('shared owner browser', () => {
  it('starts one Chromium for the owner and attaches each session to it without a browser of its own', async () => {
    const { computer, runs, socketDir } = await ready();
    await computer.act('thread-a', { action: 'open', url: page });
    await computer.act('thread-b', { action: 'open', url: page });
    const launches = runs.filter((args) => args.includes('--profile'));
    expect(launches).toHaveLength(1);
    expect(launches[0]).toContain('--proxy');
    const attaches = runs.filter((args) => args.includes('--cdp'));
    expect(attaches.length).toBeGreaterThanOrEqual(2);
    for (const attach of attaches) {
      expect(attach).toContain(cdpUrl);
      expect(attach).toContain('--pin-tab');
      expect(attach[attach.indexOf('--executable-path') + 1]).toMatch(/attach-only$/);
      expect(attach).not.toContain('--profile');
      expect(attach).not.toContain('--proxy');
      expect(attach).not.toContain('--args');
    }
    const sessions = new Set(attaches.map((args) => args[args.indexOf('--session') + 1]));
    expect(sessions.size).toBe(2);
    const targets = (await readdir(socketDir)).filter((file) => file.endsWith('.target'));
    expect(targets).toHaveLength(2);
  });

  it('follows a popup, keeps its tab id and returns to the opener when it closes', async () => {
    const { computer, tabs, switches, daemon, changed } = await ready();
    await computer.act('thread-a', { action: 'open', url: page });
    const root = [...tabs.keys()][0]!;
    expect(switches()).toHaveLength(0);

    tabs.set(root, [root, 'POPUP']);
    changed();
    await computer.act('thread-a', { action: 'tab_list' });
    expect(switches().map(({ request }) => request.tabId)).toEqual(['POPUP']);
    const viewports = daemon.filter(({ request }) => request.action === 'viewport');
    expect(viewports.at(-1)?.request).toMatchObject({ width: 1440, height: 900 });

    await computer.act('thread-a', { action: 'tab_list' });
    expect(switches()).toHaveLength(1);

    tabs.set(root, [root]);
    await computer.act('thread-a', { action: 'tab_list' });
    expect(switches().map(({ request }) => request.tabId)).toEqual(['POPUP', root]);
  });

  it('lists and switches only the tabs of its own session', async () => {
    const { computer, tabs, switches } = await ready();
    await computer.act('thread-a', { action: 'open', url: page });
    await computer.act('thread-b', { action: 'open', url: page });
    const [a, b] = [...tabs.keys()];
    const listed = await computer.act('thread-a', { action: 'tab_list' });
    expect(listed.text).toContain(`t-${a}`);
    expect(listed.text).not.toContain(`t-${b}`);
    await expect(
      computer.act('thread-a', { action: 'tab_switch', tabId: `t-${b}` }),
    ).rejects.toThrow('Choose a tab from tab_list.');
    expect(switches()).toHaveLength(0);
  });

  it('closes a session with its own daemon and leaves the owner browser running until dispose', async () => {
    const { computer, closed, tabs, runs, daemon, socketDir } = await ready();
    await computer.act('thread-a', { action: 'open', url: page });
    await computer.act('thread-b', { action: 'open', url: page });
    const [a] = [...tabs.keys()];
    tabs.set(a!, [a!, 'POPUP']);
    await computer.close('thread-a');
    expect(closed).toEqual([a]);
    const actions = daemon.map(({ request }) => request.action);
    expect(actions).toContain('tab_close');
    expect(actions).toContain('close');
    expect((await readdir(socketDir)).filter((file) => file.endsWith('.target'))).toHaveLength(1);
    const ownerCloses = () =>
      runs.filter((args) => args.at(-1) === 'close' && !args.includes('--cdp'));
    expect(ownerCloses().filter((args) => !args.includes('--all'))).toHaveLength(0);
    await computer.dispose();
    expect(ownerCloses().filter((args) => !args.includes('--all'))).toHaveLength(1);
  });
});

describe('reading a page', () => {
  const loaded = { snapshot: '- link "Next" [ref=e1]', refs: { e1: { role: 'link' } } };

  it('gives the whole page and the reason when the snapshot selector cannot be used', async () => {
    const { computer } = await ready();
    reading.snapshot = (selector) => {
      if (selector) throw new DaemonCommandError(`Selector '${selector}' did not match`);
      return loaded;
    };
    await computer.act('thread-a', { action: 'open', url: page });
    const read = await computer.act('thread-a', { action: 'snapshot', selector: 'main' });
    expect(read.text).toContain("Selector 'main' did not match");
    expect(read.text).toContain('link "Next"');
  });

  it('waits for a page that is still loading instead of returning it empty', async () => {
    const { computer, daemon } = await ready();
    await computer.act('thread-a', { action: 'open', url: page });
    daemon.length = 0;
    reading.snapshot = () =>
      daemon.some(({ request }) => request.action === 'waitforloadstate')
        ? loaded
        : { snapshot: '(empty page)', refs: {} };
    const read = await computer.act('thread-a', { action: 'click', selector: '@e1' });
    expect(read.text).toContain('link "Next"');
  });
});

describe('an element ref written as the snapshot shows it', () => {
  it('names the same element as @eN', async () => {
    const { computer, daemon } = await ready();
    await computer.act('thread-a', { action: 'open', url: page });
    await computer.act('thread-a', { action: 'click', selector: '[ref=e7]' });
    expect(daemon.find(({ request }) => request.action === 'click')?.request.selector).toBe('@e7');
  });
});

describe('opening a private address', () => {
  it('names the rule that refused it and leaves the browser alone', async () => {
    const { computer, daemon } = await ready({ publicOnly: true });
    await expect(
      computer.act('thread-a', { action: 'open', url: 'https://127.0.0.1/' }),
    ).rejects.toMatchObject({ code: 'browser_address_refused' });
    expect(daemon).toEqual([]);
  });
});

describe('a key press bound for approval', () => {
  it('runs with nothing focused and is refused once a control takes the focus', async () => {
    const { computer } = await ready();
    await computer.act('thread-a', { action: 'open', url: page });
    focus.control = undefined;
    const step = { action: 'press' as const, key: 'Escape' };
    const bound = await computer.currentPage('thread-a', step);
    expect(bound.controls).toEqual([]);
    await computer.act('thread-a', { ...step, expectTarget: bound.target });
    focus.control = {
      identity: { backendNodeId: 7 },
      controls: [{ role: 'button', name: 'Delete account' }],
    };
    await expect(
      computer.act('thread-a', { ...step, expectTarget: bound.target }),
    ).rejects.toMatchObject({ code: 'browser_target_changed' });
  });
});

describe('a dialog bound for approval', () => {
  it('names the dialog that dismissing it would answer', async () => {
    const { computer, tabs } = await ready();
    await computer.act('thread-a', { action: 'open', url: page });
    const [tab] = [...tabs.keys()];
    await computer.act('thread-a', { action: 'tab_switch', tabId: `t-${tab}` });
    focus.dialog = 'Delete everything?';
    const bound = await computer.currentPage('thread-a', { action: 'dismiss_dialog' });
    expect(bound.dialog).toBe('Delete everything?');
  });
});

describe('opening a page while a dialog is open', () => {
  it('dismisses the dialog of the page being left before it navigates', async () => {
    const { computer, daemon } = await ready();
    await computer.act('thread-a', { action: 'open', url: page });
    focus.dialog = 'Leave this page?';
    daemon.length = 0;
    await computer.act('thread-a', { action: 'open', url: page });
    const sent = daemon.map(
      ({ request }) => `${request.action}:${request.response ?? request.url ?? ''}`,
    );
    const dismissed = sent.indexOf('dialog:dismiss');
    expect(dismissed).toBeGreaterThanOrEqual(0);
    expect(sent.findIndex((entry) => entry.startsWith('navigate:'))).toBeGreaterThan(dismissed);
  });
});

describe('reopen after a crash', () => {
  it('reopens the last page in the shared browser without repeating an action', async () => {
    const { computer, crash, recover, runs, daemon } = await ready();
    await computer.act('thread-a', { action: 'open', url: page });
    const attaches = () => runs.filter((args) => args.includes('--cdp') && args.includes('open'));
    const before = attaches().length;
    crash();
    recover();
    const listed = await computer.act('thread-a', { action: 'tab_list' });
    expect(listed.text).toContain('t-W');
    expect(attaches().length).toBeGreaterThan(before);
    expect(attaches().at(-1)).toContain('about:blank');
    expect(
      daemon.some(({ request }) => request.action === 'navigate' && request.url === page),
    ).toBe(true);
    expect(daemon.some(({ request }) => request.action === 'click')).toBe(false);
  });

  it('does not retry a failed reopen inside the same call', async () => {
    const { computer, crash, runs } = await ready();
    await computer.act('thread-a', { action: 'open', url: page });
    crash('Browser connection refused');
    const attaches = () => runs.filter((args) => args.includes('--cdp') && args.includes('open'));
    const before = attaches().length;
    await expect(computer.act('thread-a', { action: 'tab_list' })).rejects.toThrow();
    expect(attaches().length).toBe(before + 1);
    const listed = await computer.act('thread-a', { action: 'tab_list' });
    expect(listed.text).toContain('t-W');
    expect(attaches().length).toBe(before + 2);
  });
});

describe('owner restart', () => {
  it('tells the model the browser was restarted when a session cannot attach to a stuck browser', async () => {
    const value = await ready({ failAttach: 'Browser connection timed out' });
    const profile = join(value.root, 'runtime', 'profiles', 'main');
    const stuck = spawn(
      process.execPath,
      ['-e', 'setTimeout(() => {}, 60000)', '--', `--user-data-dir=${profile}`],
      { stdio: 'ignore' },
    );
    cleanups.push(async () => {
      lock.target = '';
      stuck.kill('SIGKILL');
    });
    lock.target = `${hostname()}-${stuck.pid}`;
    const gone = new Promise((done) => stuck.once('exit', done));
    await expect(
      value.computer.act('thread-a', { action: 'open', url: page }),
    ).rejects.toMatchObject({
      code: 'browser_restarted',
    });
    await gone;
    expect(stuck.killed || stuck.exitCode !== null || stuck.signalCode !== null).toBe(true);
  });

  it('keeps the original failure when no owner browser is running', async () => {
    const value = await ready({ failAttach: 'Browser connection timed out' });
    lock.target = '';
    await expect(
      value.computer.act('thread-a', { action: 'open', url: page }),
    ).rejects.not.toMatchObject({
      code: 'browser_restarted',
    });
  });
});

describe('one browser profile per bot', () => {
  const launches = (runs: string[][]) => runs.filter((args) => args.includes('--profile'));
  const profileOf = (args: string[]) => args[args.indexOf('--profile') + 1]!;
  const sessionOf = (args: string[]) => args[args.indexOf('--session') + 1]!;
  const profiles = (root: string) => join(root, 'runtime', 'profiles');

  it('launches a separate Chromium and profile for each bot and shares one per bot', async () => {
    const { computer, runs, root } = await ready();
    computer.bind!('thread-a1', 'bot-a');
    computer.bind!('thread-a2', 'bot-a');
    computer.bind!('thread-b1', 'bot-b');
    await computer.act('thread-a1', { action: 'open', url: page });
    await computer.act('thread-a2', { action: 'open', url: page });
    await computer.act('thread-b1', { action: 'open', url: page });
    const started = launches(runs);
    expect(started).toHaveLength(2);
    expect(started.map(profileOf)).toEqual([
      join(profiles(root), browserProfileKey('bot-a')),
      join(profiles(root), browserProfileKey('bot-b')),
    ]);
    expect(browserProfileKey('bot-a')).not.toBe(browserProfileKey('bot-b'));
    expect(new Set(started.map(sessionOf)).size).toBe(2);
    expect(new Set(started.map((args) => args[args.indexOf('--proxy') + 1])).size).toBe(2);
  });

  it('uses the main profile when a session has no bot and never switches a started session', async () => {
    const { computer, runs, root } = await ready();
    await computer.act('thread-a', { action: 'open', url: page });
    computer.bind!('thread-a', 'bot-a');
    await computer.act('thread-a', { action: 'open', url: page });
    expect(launches(runs).map(profileOf)).toEqual([join(profiles(root), 'main')]);
    computer.bind!('thread-main', 'main');
    await computer.act('thread-main', { action: 'open', url: page });
    expect(launches(runs)).toHaveLength(1);
  });

  it('rejects an identifier that is not a safe profile key', async () => {
    const { computer } = await ready();
    for (const botId of ['../escape', 'a/b', '', 'x'.repeat(101), 'bot a'])
      expect(() => computer.bind!('thread-a', botId)).toThrow();
    await expect(computer.retire!('../escape')).rejects.toThrow();
    await expect(computer.retire!('main')).rejects.toThrow();
    expect(browserProfileKey('Bot_1-a')).toMatch(/^b-[0-9a-f]{20}$/);
    expect(browserProfileKey()).toBe('main');
  });

  it('keeps other bots profiles during the first-launch cleanup but removes legacy ones', async () => {
    const { computer, root } = await ready();
    const keep = browserProfileKey('bot-b');
    for (const name of ['owner', 'sk-legacy', 'thread-old', keep, 'main'])
      await mkdir(join(profiles(root), name), { recursive: true });
    computer.bind!('thread-a', 'bot-a');
    await computer.act('thread-a', { action: 'open', url: page });
    expect((await readdir(profiles(root))).sort()).toEqual([keep, 'main'].sort());
  });

  it('restarts one bot without touching another', async () => {
    const value = await ready();
    const { computer, runs, root } = value;
    computer.bind!('thread-a', 'bot-a');
    computer.bind!('thread-b', 'bot-b');
    await computer.act('thread-b', { action: 'open', url: page });
    const profile = join(profiles(root), browserProfileKey('bot-a'));
    const stuck = spawn(
      process.execPath,
      ['-e', 'setTimeout(() => {}, 60000)', '--', `--user-data-dir=${profile}`],
      { stdio: 'ignore' },
    );
    cleanups.push(async () => {
      lock.target = '';
      stuck.kill('SIGKILL');
    });
    lock.target = `${hostname()}-${stuck.pid}`;
    value.crash('Browser connection timed out');
    const gone = new Promise((done) => stuck.once('exit', done));
    await expect(computer.act('thread-a', { action: 'open', url: page })).rejects.toMatchObject({
      code: 'browser_restarted',
    });
    await gone;
    lock.target = '';
    value.recover();
    const botB = sessionOf(
      launches(runs).find((args) => profileOf(args).endsWith(browserProfileKey('bot-b')))!,
    );
    const closes = runs.filter(
      (args) => sessionOf(args) === botB && args.at(-1) === 'close' && !args.includes('--cdp'),
    );
    expect(closes).toHaveLength(0);
    const started = launches(runs).length;
    await computer.act('thread-b', { action: 'tab_list' });
    expect(launches(runs)).toHaveLength(started);
  });

  it('closes a bot Chromium when its last session closes and keeps the others running', async () => {
    const { computer, runs } = await ready();
    computer.bind!('thread-a1', 'bot-a');
    computer.bind!('thread-a2', 'bot-a');
    computer.bind!('thread-b', 'bot-b');
    for (const thread of ['thread-a1', 'thread-a2', 'thread-b'])
      await computer.act(thread, { action: 'open', url: page });
    const sessionA = sessionOf(
      launches(runs).find((args) => profileOf(args).endsWith(browserProfileKey('bot-a')))!,
    );
    const ownerCloses = (session: string) =>
      runs.filter(
        (args) => sessionOf(args) === session && args.at(-1) === 'close' && !args.includes('--cdp'),
      );
    await computer.close('thread-a1');
    expect(ownerCloses(sessionA)).toHaveLength(0);
    await computer.close('thread-a2');
    expect(ownerCloses(sessionA)).toHaveLength(1);
    expect(launches(runs)).toHaveLength(2);
    await computer.act('thread-a1', { action: 'open', url: page });
    expect(launches(runs)).toHaveLength(3);
  });

  it('deletes only the removed bot profile and closes its Chromium', async () => {
    const { computer, runs, root } = await ready();
    computer.bind!('thread-a', 'bot-a');
    computer.bind!('thread-b', 'bot-b');
    await computer.act('thread-a', { action: 'open', url: page });
    await computer.act('thread-b', { action: 'open', url: page });
    const dirA = join(profiles(root), browserProfileKey('bot-a'));
    const dirB = join(profiles(root), browserProfileKey('bot-b'));
    for (const dir of [dirA, dirB]) {
      await mkdir(join(dir, 'Default'), { recursive: true });
      await writeFile(join(dir, 'Default', 'Cookies'), 'cookie');
    }
    await computer.retire!('bot-a');
    await expect(readdir(dirA)).rejects.toThrow();
    expect(await readFile(join(dirB, 'Default', 'Cookies'), 'utf8')).toBe('cookie');
    const sessionA = sessionOf(launches(runs).find((args) => profileOf(args) === dirA)!);
    expect(
      runs.filter(
        (args) =>
          sessionOf(args) === sessionA && args.at(-1) === 'close' && !args.includes('--cdp'),
      ),
    ).toHaveLength(1);
    await computer.act('thread-a', { action: 'open', url: page });
    expect(launches(runs).map(profileOf).at(-1)).toBe(join(profiles(root), 'main'));
  });
});
