import { uiText, useInterfaceLanguage } from '../lib/chat-language';
import { useEffect, useRef, useState } from 'react';
import { Maximize2, Monitor } from './icons';
import { Button, Dialog, DialogContent, DialogTitle, Notice } from './ui';
import { post, errorMessage, apiResponse } from '../lib/api';
import { formatTime } from '../lib/date-format';
import type { CurrentBrowser } from '../../shared/contracts';
import { browserErrorMessage } from '../../shared/browser-errors';

const screenStates = {
  none: () => '',
  waiting: () => uiText('browser.wait'),
  opening: () => uiText('browser.opening'),
  idle: () => uiText('browser.idle'),
  missing: () => uiText('browser.none'),
  closed: () => uiText('browser.closed'),
  unavailable: () => uiText('browser.down'),
  reconnecting: () => uiText('browser.retry'),
};

export function BrowserScreen({
  data,
  threadId,
  onStopped,
}: {
  data: { currentBrowser?: CurrentBrowser | null } | null;
  threadId?: string;
  onStopped?(browserId: string): void;
}) {
  const browserId = data?.currentBrowser?.browserId;
  const activity = useRef(data?.currentBrowser?.lastActivityAt);
  activity.current = data?.currentBrowser?.lastActivityAt;
  const [error, setError] = useState('');
  const [stoppingBrowser, setStoppingBrowser] = useState<string>();
  const [screen, setScreen] = useState('');
  const [screenThread, setScreenThread] = useState<string>();
  const currentScreen = screenThread === browserId ? screen : '';
  useInterfaceLanguage();
  const [screenState, setScreenState] = useState<() => string>(() => screenStates.waiting);
  const [updated, setUpdated] = useState<Date | null>(null);
  const [enlarged, setEnlarged] = useState(false);
  const [captureAttempt, setCaptureAttempt] = useState(0);
  const [capturePaused, setCapturePaused] = useState(false);
  const imageUrl = useRef('');
  useEffect(() => {
    if (!currentScreen) setEnlarged(false);
  }, [currentScreen]);
  useEffect(() => {
    let stopped = false,
      timer: ReturnType<typeof setTimeout>;
    let blockedActivity: string | null = null;
    const controller = new AbortController();
    setScreen('');
    setUpdated(null);
    setCapturePaused(false);
    if (imageUrl.current) URL.revokeObjectURL(imageUrl.current);
    imageUrl.current = '';
    setScreenState(() => (browserId ? screenStates.opening : screenStates.idle));
    async function frame() {
      if (
        !browserId ||
        document.hidden ||
        (blockedActivity !== null && blockedActivity === (activity.current ?? ''))
      ) {
        if (!stopped) timer = setTimeout(() => void frame(), 1000);
        return;
      }
      blockedActivity = null;
      setCapturePaused(false);
      const requestedActivity = activity.current ?? '';
      try {
        const response = await apiResponse(
          threadId
            ? `/api/browser/screen?thread=${encodeURIComponent(threadId)}`
            : '/api/browser/screen',
          { cache: 'no-store', credentials: 'same-origin', signal: controller.signal },
        );
        if (stopped) return;
        const shown = response.headers.get('X-Browser-Id');
        if (!response.ok || (threadId && shown !== browserId)) {
          setScreen('');
          setUpdated(null);
          if (imageUrl.current) URL.revokeObjectURL(imageUrl.current);
          imageUrl.current = '';
          const payload = response.status === 409 ? await response.json().catch(() => null) : null;
          if (stopped) return;
          const message = browserErrorMessage(payload?.code);
          if (message || response.status === 423) {
            blockedActivity = requestedActivity;
            setCapturePaused(Boolean(message));
          }
          setScreenState(() =>
            payload?.code === 'browser_not_open'
              ? screenStates.closed
              : message
                ? () => message
                : response.status === 423
                  ? screenStates.none
                  : response.status === 404
                    ? screenStates.missing
                    : response.ok
                      ? screenStates.reconnecting
                      : screenStates.unavailable,
          );
        } else {
          const bytes = await response.blob();
          if (stopped) return;
          const next = URL.createObjectURL(bytes),
            previous = imageUrl.current;
          imageUrl.current = next;
          setScreenThread(browserId);
          setScreen(next);
          setUpdated(new Date(response.headers.get('X-Screen-Captured-At') ?? Date.now()));
          setScreenState(() => screenStates.none);
          if (previous) URL.revokeObjectURL(previous);
        }
      } catch {
        if (!stopped) {
          setScreen('');
          setUpdated(null);
          if (imageUrl.current) URL.revokeObjectURL(imageUrl.current);
          imageUrl.current = '';
          setScreenState(() => screenStates.reconnecting);
        }
      } finally {
        if (!stopped) timer = setTimeout(() => void frame(), 1000);
      }
    }
    void frame();
    return () => {
      stopped = true;
      controller.abort();
      clearTimeout(timer);
      if (imageUrl.current) URL.revokeObjectURL(imageUrl.current);
      imageUrl.current = '';
    };
  }, [browserId, threadId, captureAttempt]);
  return (
    <>
      {error && <Notice>{error}</Notice>}
      <section className="live-screen">
        <div className="browser-control">
          <div className="browser-control-heading" role="group" aria-label={uiText('browser.view')}>
            {screen && (
              <Button
                variant="ghost"
                size="icon"
                aria-label={uiText('browser.enlarge')}
                title={uiText('browser.enlarge')}
                onClick={() => setEnlarged(true)}
              >
                <Maximize2 size={16} />
              </Button>
            )}
            {capturePaused && (
              <Button
                variant="outline"
                size="sm"
                onClick={() => setCaptureAttempt((value) => value + 1)}
              >
                {uiText('browser.again')}
              </Button>
            )}
            {onStopped &&
              browserId &&
              data?.currentBrowser?.browserId === browserId &&
              data.currentBrowser.status === 'running' && (
                <Button
                  variant="ghost"
                  size="sm"
                  disabled={stoppingBrowser === browserId}
                  aria-label={uiText('browser.stop_it')}
                  onClick={() => {
                    const id = browserId;
                    setStoppingBrowser(id);
                    void post('/api/thread/stop', { all: true })
                      .then(() => {
                        setError('');
                        onStopped(id);
                      })
                      .catch((cause) => setError(errorMessage(cause)))
                      .finally(() => setStoppingBrowser(undefined));
                  }}
                >
                  {uiText('browser.stop')}
                </Button>
              )}
          </div>
          {currentScreen ? (
            <button
              className="screen-preview"
              aria-label={uiText('browser.enlarge')}
              onClick={() => setEnlarged(true)}
            >
              <img src={currentScreen} alt={uiText('browser.screen')} draggable={false} />
            </button>
          ) : (
            <div className="screen-empty">
              <Monitor size={24} />
              <p>{screenState()}</p>
            </div>
          )}
        </div>
        {updated && (
          <div className="screen-caption">
            {uiText('browser.updated', {
              time: formatTime(updated, undefined, { seconds: true }),
            })}
          </div>
        )}
      </section>

      <Dialog open={enlarged && Boolean(currentScreen)} onOpenChange={setEnlarged}>
        <DialogContent className="screen-dialog">
          <DialogTitle>{uiText('browser.screen')}</DialogTitle>
          <img src={currentScreen} alt={uiText('browser.screen')} />
          <p className="field-hint">
            {updated &&
              uiText('browser.shot', {
                time: formatTime(updated, undefined, { seconds: true }),
              })}
          </p>
        </DialogContent>
      </Dialog>
    </>
  );
}
