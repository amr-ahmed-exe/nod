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
    id: 'bot-main',
    name: 'Nod',
    role: 'Primary assistant',
    summary: 'Coordinates synthetic tasks and daily briefs.',
    color: 'blush',
    emoji: '',
    imageId: null,
    isMain: true,
    createdAt: '2026-01-01T00:00:00.000Z',
  },
  {
    id: 'bot-research',
    name: 'Researcher',
    role: 'Synthetic notes',
    summary: 'Summarizes synthetic fixtures without external calls.',
    color: 'cobalt',
    emoji: '',
    imageId: null,
    isMain: false,
    createdAt: '2026-01-01T00:00:00.000Z',
  },
];

async function installSyntheticRuntime(page: Page, theme: string) {
  await page.clock.install({ time: new Date('2026-01-01T12:00:00.000Z') });

  await page.addInitScript((initialTheme) => {
    window.localStorage.setItem('nod.theme', initialTheme);
    document.documentElement.setAttribute('data-theme', initialTheme);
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
    if (url.pathname === '/api/agents' || url.pathname === '/api/bots') {
      return json({ agents: SYNTHETIC_BOTS, bots: SYNTHETIC_BOTS });
    }
    if (url.pathname === '/api/rooms') {
      return json({
        rooms: [
          {
            id: 'room-main',
            name: 'Nod',
            kind: 'direct',
            botIds: ['bot-main'],
            updatedAt: '2026-01-01T12:00:00.000Z',
          },
        ],
      });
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
      return json({ providers: [], selected: null });
    }
    if (url.pathname === '/api/schedules') {
      return json({ schedules: [] });
    }
    if (url.pathname === '/api/tasks') {
      return json({ tasks: [] });
    }
    if (url.pathname === '/api/apps') {
      return json({ apps: [], connected: [] });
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
        items: [
          {
            id: 'art-1',
            pageId: null,
            title: 'Weekly Brief',
            name: 'weekly-brief.html',
            kind: 'document',
            mimeType: 'text/html',
            size: 2048,
            versionsCount: 2,
            downloadFormats: ['html', 'txt'],
            createdAt: '2026-01-01T12:00:00.000Z',
            updatedAt: '2026-01-01T12:00:00.000Z',
          },
        ],
        total: 1,
        limit: 50,
        offset: 0,
      });
    }
    if (url.pathname === '/api/approvals') {
      return json({ approvals: [] });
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

      await page.goto('/pages?tab=artifacts');
      await expect(page.locator('html')).toHaveAttribute('data-theme', theme);
      await page.waitForLoadState('networkidle');
      await expect(page.getByText('Weekly Brief')).toBeVisible();
      await expect(page.getByRole('button', { name: 'Download .txt' })).toBeVisible();
      const artifactsText = (await page.locator('body').textContent()) ?? '';
      expect(EMOJI_PATTERN.test(artifactsText)).toBe(false);
    });
  }
});
