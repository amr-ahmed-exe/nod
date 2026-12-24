import { useEffect, useState } from 'react';
import type { Activity, Turn } from '../../shared/contracts';
import { browsingNow, chatBrowser } from '../lib/browser-panel';
import { useBrowserState } from './use-browser-state';

const offered = new Set<string>();

export function useBrowserPanel({
  visible,
  phone,
  threadId,
  turns,
  activity,
}: {
  visible: boolean;
  phone: boolean;
  threadId: string;
  turns: Turn[];
  activity: Activity[];
}) {
  const [open, setOpen] = useState(false);
  const [focus, setFocus] = useState(false);
  const handoff = turns.find((turn) => turn.handoffMessageId)?.id;
  const enabled = visible && !phone;
  const { data } = useBrowserState(visible, threadId, open || activity.length > 0);
  const browser = chatBrowser(data?.currentBrowser, threadId, turns);
  const running = Boolean(browser && browser.status !== 'closed');
  const shown = enabled && open && Boolean(handoff || !data || browser);
  useEffect(() => {
    if (!enabled || !handoff || offered.has(handoff)) return;
    offered.add(handoff);
    setFocus(false);
    setOpen(true);
  }, [enabled, handoff]);
  useEffect(() => {
    if (enabled && open && !shown) setOpen(false);
  }, [enabled, open, shown]);
  return {
    open: shown,
    available: enabled && (shown || Boolean(handoff) || running),
    browsing: browsingNow(browser, activity),
    canTakeOver: running && !handoff,
    handoff,
    browser,
    focus,
    show() {
      setFocus(true);
      setOpen(true);
    },
    close() {
      setOpen(false);
    },
  };
}
