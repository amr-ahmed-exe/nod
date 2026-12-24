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
