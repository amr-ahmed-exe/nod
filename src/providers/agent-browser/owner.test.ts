import { mkdir, mkdtemp, readFile, readdir, rm } from 'node:fs/promises';
import { hostname, tmpdir } from 'node:os';
import { join } from 'node:path';
import { spawn } from 'node:child_process';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { createAgentBrowserComputer } from './index.ts';
import type { watchBrowser } from './browser-watch.ts';

const lock = vi.hoisted(() => ({ target: '' }));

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

async function harness(options: { failAttach?: string } = {}) {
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
    if (request.action === 'dialog') return { hasDialog: false };
    if (request.action === 'url') return { url: page };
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
    privateNetwork: true,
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
    const profile = join(value.root, 'runtime', 'profiles', 'owner');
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
