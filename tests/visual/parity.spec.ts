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
    usageData: false,
    traces: false,
  },
  capabilities: {
    developer: false,
    traces: false,
  },
};

const SYNTHETIC_BOTS = [
  {
    id: 'bot-research',
    name: 'Researcher',
    description: 'Summarizes synthetic fixtures without external calls.',
    color: 'cobalt',
    emoji: '',
    imageId: null,
    chatId: 'thread-bot-research',
    memoryMode: 'own',
    apps: [],
    skills: [],
    model: null,
    lastActiveAt: '2026-01-01T11:50:00.000Z',
    createdAt: '2026-01-01T00:00:00.000Z',
  },
];

const SYNTHETIC_ROOMS = [
  {
    id: 'room-ops',
    name: 'Ops Room',
    revision: 1,
    members: [
      { id: 'main', name: 'Main' },
      { id: 'bot-research', name: 'Researcher' },
    ],
    updatedAt: '2026-01-01T12:00:00.000Z',
  },
];

async function installSyntheticRuntime(page: Page, theme: string, selectLog?: string[]) {
  let activeBotId: string | null = 'main';
  let activeRoomId: string | null = null;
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
        threadId: activeRoomId
          ? `thread-${activeRoomId}`
          : activeBotId === 'bot-research'
            ? 'thread-bot-research'
            : 'thread-main',
        botId: activeRoomId ? null : activeBotId,
        roomId: activeRoomId,
        agents: SYNTHETIC_BOTS,
        rooms: SYNTHETIC_ROOMS,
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
            text: `Active context: ${activeRoomId ?? activeBotId ?? 'main'}`,
            turnId: null,
            createdAt: '2026-01-01T11:56:00.000Z',
            attachments: [],
          },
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
    const agentSelect = /^\/api\/agents\/([^/]+)\/select$/.exec(url.pathname);
    if (agentSelect && route.request().method() === 'POST') {
      const targetId = agentSelect[1]!;
      selectLog?.push(`agent:${targetId}`);
      if (targetId !== 'main' && !SYNTHETIC_BOTS.some((b) => b.id === targetId)) {
        return json({ error: 'Bot not found.' }, 404);
      }
      activeBotId = targetId;
      activeRoomId = null;
      return json({ ok: true, activeBotId });
    }
    const roomSelect = /^\/api\/rooms\/([^/]+)\/select$/.exec(url.pathname);
    if (roomSelect && route.request().method() === 'POST') {
      const targetId = roomSelect[1]!;
      selectLog?.push(`room:${targetId}`);
      activeRoomId = targetId;
      activeBotId = null;
      return json({ ok: true, id: targetId });
    }
    if (url.pathname === '/api/agents' || url.pathname === '/api/bots') {
      return json({ agents: SYNTHETIC_BOTS, bots: SYNTHETIC_BOTS, rooms: SYNTHETIC_ROOMS });
    }
    if (url.pathname === '/api/rooms') {
      return json({ rooms: SYNTHETIC_ROOMS });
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

      await page.goto('/bots');
      await expect(page.locator('html')).toHaveAttribute('data-theme', theme);
      await page.waitForLoadState('networkidle');

      const botsText = (await page.locator('body').textContent()) ?? '';
      expect(EMOJI_PATTERN.test(botsText)).toBe(false);

      if (process.env.NOD_VISUAL_SNAPSHOTS === '1') {
        await expect(page).toHaveScreenshot(`bots-${theme}-${testInfo.project.name}.png`, {
          fullPage: false,
        });
      }

      await page.goto('/artifacts');
      await expect(page.locator('html')).toHaveAttribute('data-theme', theme);
      await page.waitForLoadState('networkidle');
      await expect(page.getByText('Weekly Brief')).toBeVisible();
      await expect(page.getByRole('button', { name: 'Docs', exact: true })).toBeVisible();
      const artifactsText = (await page.locator('body').textContent()) ?? '';
      expect(EMOJI_PATTERN.test(artifactsText)).toBe(false);
    });
  }

  test('switches cleanly between Main, secondary bot, and room from sidebar', async ({ page }) => {
    const selectLog: string[] = [];
    await installSyntheticRuntime(page, 'amoled', selectLog);
    await page.goto('/');
    await page.waitForLoadState('networkidle');

    const botButton = page.locator('nav.chat-list button.chat-list-item', {
      hasText: 'Researcher',
    });
    const roomButton = page.locator('nav.chat-list button.chat-list-item', {
      hasText: 'Ops Room',
    });
    const mainButton = page.locator('nav.chat-list button.chat-list-item', {
      hasText: 'Main',
    });

    await botButton.click();
    await expect(botButton).toHaveAttribute('aria-current', 'page');
    await roomButton.click();
    await expect(roomButton).toHaveAttribute('aria-current', 'page');
    await mainButton.click();
    await expect(mainButton).toHaveAttribute('aria-current', 'page');
    await botButton.click();
    await expect(botButton).toHaveAttribute('aria-current', 'page');

    expect(selectLog).toEqual([
      'agent:bot-research',
      'room:room-ops',
      'agent:main',
      'agent:bot-research',
    ]);
  });
});
