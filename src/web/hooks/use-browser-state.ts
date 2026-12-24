import { useEffect, useState } from 'react';
import type { CurrentBrowser } from '../../shared/contracts';
import { api, errorMessage } from '../lib/api';

type BrowserState = { currentBrowser: CurrentBrowser | null };

export function useBrowserState(enabled = true, threadId?: string, watching = true) {
  const [data, setData] = useState<BrowserState | null>(null);
  const [error, setError] = useState('');
  useEffect(() => {
    if (!enabled) return;
    const every = watching ? 2500 : 10_000;
    const controller = new AbortController();
    let timer: ReturnType<typeof setTimeout>;
    async function refresh() {
      if (document.hidden) {
        timer = setTimeout(() => void refresh(), every);
        return;
      }
      try {
        const next = await api<BrowserState>(
          threadId ? `/api/browser?thread=${encodeURIComponent(threadId)}` : '/api/browser',
          { signal: controller.signal },
        );
        if (!controller.signal.aborted) {
          setData(next);
          setError('');
        }
      } catch (cause) {
        if (!controller.signal.aborted) {
          setData(null);
          setError(errorMessage(cause));
        }
      } finally {
        if (!controller.signal.aborted) timer = setTimeout(() => void refresh(), every);
      }
    }
    void refresh();
    return () => {
      controller.abort();
      clearTimeout(timer);
    };
  }, [enabled, threadId, watching]);
  function browserStopped(browserId: string) {
    setData((current) =>
      current?.currentBrowser?.browserId === browserId
        ? { currentBrowser: { ...current.currentBrowser, status: 'cancelled' } }
        : current,
    );
  }
  return { data, error, browserStopped };
}
