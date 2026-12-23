import type { Activity, CurrentBrowser, Turn } from '../../shared/contracts';

export function chatBrowser(
  current: CurrentBrowser | null | undefined,
  threadId: string,
  turns: Pick<Turn, 'sessionId'>[],
) {
  if (!current) return null;
  const own =
    current.browserId === threadId || turns.some((turn) => turn.sessionId === current.browserId);
  return own ? current : null;
}

export function browsingNow(browser: CurrentBrowser | null, activity: Activity[]) {
  if (!browser) return false;
  const used = Date.parse(browser.lastActivityAt);
  return activity.some((item) => item.doing !== 'queued' && used >= Date.parse(item.since));
}
