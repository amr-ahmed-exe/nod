import { expect, test, type Page } from '@playwright/test';

const THEMES = ['light', 'dark', 'amoled', 'semi-amoled', 'cmlk'] as const;
const EMOJI_PATTERN = /\p{Extended_Pictographic}/u;

const SYNTHETIC_SESSION = {
  user: {
    id: 'owner-synthetic',
    name: 'Synthetic Owner',
    email: 'owner@example.invalid',
    avatarUrl: null,
  },
  settings: {
    theme: 'dark',
    onboardingCompleted: true,
    botsIntroSeen: true,
    usageData: false,
    traces: false,
  },
  capabilities: {
    developer: false,
    traces: false,
  },
};

const BOT_ID = '11111111-2222-4333-8444-555555555555';

const SYNTHETIC_BOTS = [
  {
    id: BOT_ID,
    name: 'Researcher',
    job: 'Summarizes synthetic fixtures without external calls.',
    instructions: '',
    avatar: '',
    model: { connectionId: 'synthetic', modelId: 'gpt-4o', effort: 'medium' },
    createdAt: '2026-01-01T00:00:00.000Z',
    status: 'idle',
    question: null,
    lastMessage: null,
    latestReply: null,
  },
];

async function installSyntheticRuntime(page: Page, theme: string, replies: object[] = []) {
  await page.clock.install({ time: new Date('2026-01-01T12:00:00.000Z') });

  await page.addInitScript((initialTheme) => {
    window.localStorage.setItem('nod.theme', initialTheme);
    document.documentElement?.setAttribute('data-theme', initialTheme);
  }, theme);

  await page.route('**/*', async (route) => {
    const url = new URL(route.request().url());
    if (url.hostname !== '127.0.0.1' && url.hostname !== 'localhost') {
      await route.abort('blockedbyclient');
      return;
    }
    if (!url.pathname.startsWith('/api/')) {
      await route.continue();
      return;
    }

    const json = (payload: unknown, status = 200) =>
      route.fulfill({
        status,
        contentType: 'application/json',
        body: JSON.stringify(payload),
      });

    if (url.pathname === '/api/health') {
      return json({ ok: true, status: 'ready' });
    }
    if (url.pathname === '/api/session') {
      return json({
        ...SYNTHETIC_SESSION,
        settings: { ...SYNTHETIC_SESSION.settings, theme },
      });
    }
    if (url.pathname === '/api/account') {
      return json({
        ...SYNTHETIC_SESSION,
        settings: { ...SYNTHETIC_SESSION.settings, theme },
      });
    }
    if (url.pathname === '/api/state') {
      return json({
        threadId: 'thread-main',
        bots: SYNTHETIC_BOTS,
        tasks: [],
        turns: [],
        activeTurn: null,
        pendingApprovals: [],
        pendingInteractions: [],
        messages: [
          {
            id: 'msg-1',
            role: 'user',
            text: 'Show today synthetic summary.',
            turnId: null,
            createdAt: '2026-01-01T11:55:00.000Z',
            attachments: [],
          },
          {
            id: 'msg-2',
            role: 'assistant',
            text: 'Active context: main',
            turnId: null,
            createdAt: '2026-01-01T11:56:00.000Z',
            attachments: [],
          },
          ...replies,
        ],
        activity: [],
        approvals: [],
        configuration: {
          provider: 'openai',
          model: 'gpt-4o',
          llmReady: true,
          modelReconnect: false,
          integrationsReady: true,
          conversationResetEnabled: true,
        },
      });
    }
    if (url.pathname === '/api/bots') {
      return json(SYNTHETIC_BOTS);
    }
    if (url.pathname === '/api/messages') {
      return json({
        messages: [
          {
            id: 'msg-1',
            role: 'user',
            content: 'Show today synthetic summary.',
            createdAt: '2026-01-01T11:55:00.000Z',
          },
          {
            id: 'msg-2',
            role: 'assistant',
            content: 'All synthetic checks are green and ready for review.',
            createdAt: '2026-01-01T11:56:00.000Z',
          },
        ],
      });
    }
    if (url.pathname === '/api/events') {
      return route.fulfill({
        status: 200,
        contentType: 'text/event-stream',
        body: 'event: ready\ndata: {}\n\n',
      });
    }
    if (url.pathname === '/api/models') {
      return json({ connections: [], selection: null, providers: [], work: {} });
    }
    if (url.pathname === '/api/schedules') {
      return json([]);
    }
    if (url.pathname === '/api/tasks') {
      return json([]);
    }
    if (url.pathname === '/api/apps' || url.pathname === '/api/apps/catalog') {
      return json([]);
    }
    if (url.pathname === '/api/trust') {
      return json({ rules: [], approvals: [], entries: [] });
    }
    if (url.pathname === '/api/channels') {
      return json({ channels: [] });
    }
    if (url.pathname === '/api/memory') {
      return json({ notes: [], areas: [] });
    }
    if (url.pathname === '/api/vault' || url.pathname === '/api/credentials') {
      return json({ items: [] });
    }
    if (url.pathname === '/api/usage') {
      return json({ totalCostUsd: 0, entries: [] });
    }
    if (url.pathname === '/api/pages') {
      return json([]);
    }
    if (url.pathname === '/api/artifacts') {
      return json({
        artifacts: [
          {
            id: 'art-1',
            title: 'Weekly Brief',
            type: 'docs',
            version: 2,
            createdAt: '2026-01-01T12:00:00.000Z',
            artifact: {
              id: 'art-1',
              name: 'weekly-brief.html',
              mimeType: 'text/html',
              size: 2048,
              url: '/api/artifacts/art-1',
            },
          },
        ],
        total: 1,
      });
    }
    if (url.pathname === '/api/preferences') {
      return json({ dateFormat: 'auto', timeZone: 'UTC', language: 'en' });
    }
    if (url.pathname === '/api/vault/activity') {
      return json({ week: { signIns: 0, payments: 0, held: 0 }, entries: [] });
    }
    if (url.pathname === '/api/speech') {
      return json({ enabled: false, voices: [], selectedVoice: null });
    }
    if (url.pathname === '/api/approvals') {
      return json([]);
    }
    return json({ ok: true });
  });
}

test.describe('visual parity and theme contract', () => {
  for (const theme of THEMES) {
    test(`renders chat and bots cleanly in ${theme} theme without disallowed emojis`, async ({
      page,
    }, testInfo) => {
      test.setTimeout(90_000);
      await installSyntheticRuntime(page, theme);

      await page.goto('/');
      await expect(page.locator('html')).toHaveAttribute('data-theme', theme);
      await page.waitForLoadState('networkidle');

      const bodyText = (await page.locator('body').textContent()) ?? '';
      expect(EMOJI_PATTERN.test(bodyText)).toBe(false);

      if (process.env.NOD_VISUAL_SNAPSHOTS === '1') {
        await expect(page).toHaveScreenshot(`chat-${theme}-${testInfo.project.name}.png`, {
          fullPage: false,
        });
      }

      await page.goto('/artifacts');
      await expect(page.locator('html')).toHaveAttribute('data-theme', theme);
      await expect(page.getByText('Weekly Brief')).toBeVisible({ timeout: 20_000 });
      await expect(page.getByRole('button', { name: 'Docs', exact: true })).toBeVisible();
      const artifactsText = (await page.locator('body').textContent()) ?? '';
      expect(EMOJI_PATTERN.test(artifactsText)).toBe(false);
    });
  }

  test('shows the answer choices and attached file of a reply', async ({ page }, testInfo) => {
    await installSyntheticRuntime(page, 'dark', [
      {
        id: 'msg-4',
        role: 'user',
        text: 'Use these synthetic prices.',
        turnId: null,
        createdAt: '2026-01-01T11:56:30.000Z',
        attachments: [
          {
            id: '44444444-2222-4333-8444-555555555555',
            name: 'synthetic-prices.csv',
            mimeType: 'text/csv',
            size: 24,
            url: '/api/artifacts/44444444-2222-4333-8444-555555555555',
          },
        ],
      },
      {
        id: 'msg-3',
        role: 'assistant',
        text: 'Which synthetic city?',
        turnId: null,
        createdAt: '2026-01-01T11:57:00.000Z',
        attachments: [],
        answerChoices: {
          options: [{ id: '33333333-2222-4333-8444-555555555555', label: 'Cairo' }],
          multiple: false,
        },
        answerChoicesPending: true,
      },
    ]);
    await page.goto('/');
    if (testInfo.project.name === 'mobile')
      await page.getByRole('link', { name: /^Nod\b/ }).click();
    await expect(page.getByText('Cairo')).toBeVisible();
    await expect(page.getByText('synthetic-prices.csv').first()).toBeVisible();
  });

  test('opens a chat from the phone list and returns with the back arrow', async ({
    page,
  }, testInfo) => {
    test.skip(testInfo.project.name !== 'mobile', 'The list screen is the phone layout.');
    await installSyntheticRuntime(page, 'amoled');
    await page.goto('/');
    await expect(page).toHaveURL(/\/chats$/);
    await page.getByRole('link', { name: /^Researcher/ }).click();
    await expect(page).toHaveURL(new RegExp(`/bot/${BOT_ID}$`));
    await page.getByRole('button', { name: 'Back to chats' }).click();
    await expect(page).toHaveURL(/\/chats$/);
    await expect(page.getByRole('navigation', { name: 'Main' })).toBeVisible();
  });

  test('switches cleanly between Nod and a bot from the sidebar', async ({ page }, testInfo) => {
    test.skip(testInfo.project.name === 'mobile', 'Phones switch chats from the list screen.');
    await installSyntheticRuntime(page, 'amoled');
    await page.goto('/');
    const nav = page.getByRole('navigation', { name: 'Chats' });
    const main = nav.getByRole('link', { name: /^Nod\b/ });
    const bot = nav.getByRole('link', { name: /^Researcher/ });

    await expect(main).toHaveAttribute('aria-current', 'page');
    await bot.click();
    await expect(bot).toHaveAttribute('aria-current', 'page');
    await expect(page).toHaveURL(new RegExp(`/bot/${BOT_ID}$`));
    await main.click();
    await expect(main).toHaveAttribute('aria-current', 'page');
    await expect(page).toHaveURL(/\/$/);
  });
});

const PAGES = [
  '/',
  '/artifacts',
  '/apps',
  '/jobs',
  '/tasks',
  '/channels',
  '/usage',
  '/vault',
  '/settings',
  `/bot/${BOT_ID}`,
  '/privacy',
];
const NOT_A_DRAG =
  'button, a, input, textarea, select, label, summary, [role="button"], [role="tab"], [contenteditable="true"]';

async function fakeDesktop(page: Page, language: string) {
  await page
    .context()
    .addCookies([{ name: 'nod.language', value: language, url: 'http://127.0.0.1:4317' }]);
  await page.addInitScript(() => {
    const calls = { drag: 0, maximize: 0 };
    Object.assign(window, {
      windowCalls: calls,
      nodDesktop: {
        windowControlsAvailable: true,
        getSettings: async () => ({}),
        status: async () => ({ phase: 'ready' }),
        onStatus: () => () => {},
        getConnection: async () => null,
        getPreferences: async () => ({}),
        onPreferences: () => () => {},
        onOpenSettings: () => () => {},
        setTheme: async () => {},
        getWindowState: async () => ({ maximized: false }),
        onWindowState: () => () => {},
        dragWindow: async () => void calls.drag++,
        toggleMaximizeWindow: async () => void calls.maximize++,
        minimizeWindow: async () => {},
        closeWindow: async () => {},
      },
    });
  });
}

async function mockPageData(page: Page) {
  const data: Record<string, unknown> = {
    '/api/channels': { channels: [], deliveries: [], inbox: [], error: null },
    '/api/privacy': { content: null },
    '/api/vault': [],
    '/api/trust': {
      entries: [],
      limit: null,
      month: {
        backgroundUsd: 0,
        daily: [],
        days: 31,
        elapsedDays: 1,
        forecastUsd: 0,
        outside: [],
        planUsage: false,
        planUsd: 0,
        spentUsd: 0,
        start: '2026-01-01',
        unpriced: false,
      },
      next: null,
      preparation: { monthlyUsd: 0, reached: false, reservedUsd: 0, spentUsd: 0 },
      taskUsd: 0,
      week: { actions: 0, planUsd: 0, spentUsd: 0, things: 0 },
    },
    '/api/jobs/profile': {
      portals: {},
      revision: 1,
      profile: {
        applyLimits: { daily: 1, perCompany: 1 },
        followUpDays: 3,
        intro: '',
        inviteLimits: { daily: 1, weekly: 1 },
        languageRule: { byCountry: {}, default: 'en' },
        languages: [],
        links: [],
        location: '',
        name: '',
        noLuck: { noAcceptDays: 1, noReplyDays: 1 },
        programmes: [],
        regions: [],
        targetRoles: [],
        waves: { max: 1, size: 1 },
        workAuthorization: '',
      },
    },
    '/api/jobs/templates': { examples: false, revision: 1, templates: [] },
    '/api/jobs/postings': {
      counts: { applied: 0, new: 0, shortlisted: 0, skipped: 0 },
      postings: [],
      total: 0,
    },
    '/api/jobs/sources': {
      boards: [],
      channels: [],
      companies: 0,
      sweepDue: false,
      switches: [],
    },
    '/api/cli-tools': { available: false, enabled: false, tools: [] },
    '/api/devices': {
      available: false,
      codeExpiresAt: null,
      devices: [],
      enabled: false,
      problem: null,
      running: false,
    },
    '/api/memory/bots': [],
    '/api/memory': {
      notes: [],
      archive: [],
      skills: [],
      addedSkills: [],
      builtInSkills: [],
      skillArchive: [],
      maintenanceFailure: null,
      saving: false,
      sensitive: false,
    },
    '/api/channel-settings': { ready: true, channels: [] },
    '/api/jobs/setup': { items: [], mainCv: null },
    '/api/jobs/cvs': [],
    [`/api/bots/${BOT_ID}/messages`]: { messages: [], hasMore: false },
    '/api/artifacts/art-1/versions': {
      versions: [
        {
          version: 1,
          createdAt: '',
          artifact: {
            id: 'art-1',
            name: 'shot.png',
            mimeType: 'image/png',
            size: 8,
            url: '/api/artifacts/art-1',
          },
        },
      ],
    },
  };
  await page.route('**/api/**', (route) => {
    const body = data[new URL(route.request().url()).pathname];
    return body === undefined
      ? route.fallback()
      : route.fulfill({ contentType: 'application/json', body: JSON.stringify(body) });
  });
}

function chatState(extra: object) {
  const at = '2026-01-01T11:56:00.000Z';
  return JSON.stringify({
    threadId: 'thread-main',
    bots: SYNTHETIC_BOTS,
    tasks: [],
    turns: [],
    activity: [],
    messages: [
      {
        id: 'msg-2',
        role: 'assistant',
        text: '[Add card](/vault?add=card)',
        turnId: null,
        createdAt: at,
        attachments: [],
      },
    ],
    configuration: { llmReady: true, integrationsReady: true },
    ...extra,
  });
}

async function expectWindowButtons(page: Page, screen: string) {
  await expect(page.locator('.desktop-window-btn'), screen).toHaveCount(3);
  await expect
    .poll(
      () =>
        page.evaluate(() => {
          const layer = document.querySelector<HTMLElement>('.desktop-window-layer')!;
          const found: string[] = [];
          for (const button of layer.querySelectorAll('button')) {
            const box = button.getBoundingClientRect();
            const top = document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2);
            if (top?.closest('button') !== button)
              found.push(`covered by ${top?.tagName}.${top?.getAttribute('class')}`);
          }
          const area = layer.getBoundingClientRect();
          layer.style.visibility = 'hidden';
          for (const element of document.querySelectorAll(
            'button, a[href], input, textarea, h1, h2',
          )) {
            if (layer.contains(element)) continue;
            const box = element.getBoundingClientRect();
            const left = Math.max(box.left, area.left);
            const right = Math.min(box.right, area.right);
            const top = Math.max(box.top, area.top);
            const bottom = Math.min(box.bottom, area.bottom);
            if (right - left <= 1 || bottom - top <= 1) continue;
            const hit = document.elementFromPoint((left + right) / 2, (top + bottom) / 2);
            if (hit && element.contains(hit))
              found.push(`under the buttons: ${element.tagName}.${element.getAttribute('class')}`);
          }
          layer.style.visibility = '';
          return found;
        }),
      { message: screen },
    )
    .toEqual([]);
  const box = (await page.locator('.desktop-window-controls').boundingBox())!;
  const rtl = await page.evaluate(() => document.documentElement.dir === 'rtl');
  expect(box.x < page.viewportSize()!.width / 2, screen).toBe(rtl);
}

async function windowCalls(page: Page) {
  return page.evaluate(
    () => ({ ...(window as unknown as { windowCalls: object }).windowCalls }) as never,
  ) as Promise<{ drag: number; maximize: number }>;
}

async function expectNoErrorScreen(page: Page, screen: string) {
  await expect(page.locator('[data-crashed], .notice-error'), screen).toHaveCount(0);
}

async function expectDrag(page: Page, screen: string) {
  const x = await page.evaluate((interactive) => {
    for (let at = 60; at < window.innerWidth - 60; at += 6) {
      const element = document.elementFromPoint(at, 5);
      if (element && !element.closest(interactive)) return at;
    }
    return null;
  }, NOT_A_DRAG);
  expect(x, screen).not.toBeNull();
  const before = await windowCalls(page);
  await page.mouse.click(x!, 5);
  expect((await windowCalls(page)).drag, screen).toBe(before.drag + 1);
  await page.mouse.click(x!, 5, { clickCount: 2 });
  expect((await windowCalls(page)).maximize, screen).toBe(before.maximize + 1);
}

test.describe('desktop window buttons', () => {
  test.beforeEach(() => {
    test.skip(test.info().project.name !== 'laptop', 'The test sets its own widths.');
    test.setTimeout(180_000);
  });

  for (const language of ['en', 'ar']) {
    test(`stay on top of every screen in ${language}`, async ({ page }) => {
      await installSyntheticRuntime(page, 'dark');
      await mockPageData(page);
      await fakeDesktop(page, language);
      const shots = process.env.NOD_WINDOW_SHOTS;
      const check = async (screen: string, drag = true, failed = false) => {
        await page.waitForLoadState('networkidle');
        if (!failed) await expectNoErrorScreen(page, screen);
        await expectWindowButtons(page, screen);
        if (shots)
          await page.screenshot({
            path: `${shots}/window-${language}-${screen.replace(/[^a-z0-9]+/gi, '-')}.png`,
          });
        if (drag) await expectDrag(page, screen);
      };
      for (const width of [1280, 760, 390]) {
        await page.setViewportSize({ width, height: 800 });
        for (const path of width === 390 ? [...PAGES, '/chats'] : PAGES) {
          await page.goto(path);
          await check(`${path} at ${width}`);
        }
      }

      await page.setViewportSize({ width: 1280, height: 800 });
      await page.goto('/artifacts');
      await expect(page.locator('.artifacts-card-title').first()).toBeVisible();
      await page.locator('.artifacts-card-title').first().click();
      await expect(page.locator('.artifact-drawer-header')).toBeVisible();
      await check('artifact drawer');

      await page.goto(`/bot/${BOT_ID}`);
      await page.locator('.chat-pill').click();
      await expect(page.locator('.panel-head')).toBeVisible();
      await check('bot panel');

      for (const path of [
        '/settings/general',
        '/settings/models',
        '/settings/devices',
        '/usage',
        '/vault',
      ]) {
        await page.goto(path);
        await expect(page.getByRole('dialog').first()).toBeVisible();
        await page.waitForLoadState('networkidle');
        await expect(page.getByRole('dialog').first(), path).toBeVisible();
        await check(`settings ${path}`);
      }

      await page.goto('/');
      await page.locator('.sidebar .button-icon').first().click();
      await expect(page.getByRole('dialog')).toBeVisible();
      await expectWindowButtons(page, 'open dialog');
      await page.locator('.desktop-window-btn').first().click();
      await expect(page.getByRole('dialog'), 'a window button keeps the dialog').toBeVisible();

      const state = (extra: object) =>
        page.route('**/api/state*', (route) =>
          route.fulfill({ contentType: 'application/json', body: chatState(extra) }),
        );
      await state({
        roomId: 'room-1',
        rooms: [
          { id: 'room-1', name: 'Team', memberIds: [BOT_ID], members: [BOT_ID], threadId: 't' },
        ],
      });
      await page.goto('/');
      await check('room');

      await state({});
      await page.goto('/');
      await page.getByRole('link', { name: 'Add card', exact: true }).click();
      await expect(page.locator('.private-entry-workspace').first()).toBeVisible();
      await check('private entry');

      await state({
        turns: [
          {
            id: 'turn-1',
            status: 'waiting',
            handoffMessageId: 'msg-2',
            createdAt: '2026-01-01T11:56:00.000Z',
          },
        ],
      });
      await page.goto('/');
      await expect(page.locator('#browser-panel')).toBeVisible();
      await check('live browser panel');

      await page.route('**/api/session', (route) =>
        route.fulfill({
          contentType: 'application/json',
          body: JSON.stringify({
            ...SYNTHETIC_SESSION,
            settings: { ...SYNTHETIC_SESSION.settings, onboardingCompleted: false },
          }),
        }),
      );
      await page.goto('/onboarding');
      await expect(page.locator('.ob-welcome')).toBeVisible();
      await check('first-run welcome', false);
      await page.locator('.ob-welcome button').last().click();
      await expect(page.locator('.ob-header')).toBeVisible();
      await check('first-run setup');
      await page.unroute('**/api/session');

      await page.route('**/setup-ui/*', (route) => {
        const name = new URL(route.request().url()).pathname.split('/').pop()!;
        return route.fulfill({ path: `dist/desktop-ui/${name}` });
      });
      await page.goto('/setup-ui/index.html');
      await expect(page.locator('.desktop-titlebar')).toBeVisible();
      await expectWindowButtons(page, 'startup window');
      if (shots) await page.screenshot({ path: `${shots}/window-${language}-startup.png` });

      await page.route('**/api/artifacts*', (route) =>
        route.fulfill({ contentType: 'application/json', body: '{"artifacts":[null]}' }),
      );
      await page.goto('/artifacts');
      await expect(page.locator('.empty-state')).toBeVisible();
      await expect(page.locator('.sidebar'), 'one broken item keeps the workspace').toBeVisible();
      await check('broken page', true, true);

      await page.route('**/api/state*', (route) =>
        route.fulfill({
          contentType: 'application/json',
          body: '{"threadId":"thread-main","bots":[],"turns":[],"messages":[],"roomId":"r","rooms":[null]}',
        }),
      );
      await page.goto('/');
      await expect(page.locator('.empty-state')).toBeVisible();
      await expect(page.locator('.sidebar')).toHaveCount(0);
      await check('crashed workspace', true, true);

      await page.route('**/api/session', (route) => route.fulfill({ status: 500, body: '{}' }));
      await page.goto('/');
      await expect(page.locator('.initial-loading')).toBeVisible();
      await check('no session', true, true);

      await page.route('**/api/session', () => {});
      await page.goto('/');
      await expect(page.locator('.setup-progress, .initial-loading').first()).toBeVisible();
      await expectWindowButtons(page, 'loading');
    });
  }

  test('are absent in a browser and on a phone', async ({ page }) => {
    await installSyntheticRuntime(page, 'dark');
    for (const width of [1280, 390]) {
      await page.setViewportSize({ width, height: 800 });
      await page.goto('/artifacts');
      await expect(page.locator('.page-header')).toBeVisible();
      await expect(page.locator('.desktop-window-layer, .desktop-titlebar')).toHaveCount(0);
      expect(await page.evaluate(() => document.documentElement.dataset.desktop)).toBeUndefined();
    }
  });
});
