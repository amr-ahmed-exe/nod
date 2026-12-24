import { useEffect, useRef } from 'react';
import type { Activity, CurrentBrowser } from '../../shared/contracts';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';
import { BrowserScreen } from './browser-screen';
import { X } from './icons';
import { LiveLine } from './live-line';
import { TakeOverButton } from './take-over-button';
import { Button } from './ui';
import '../pages/browser.css';
import './browser-panel.css';

export function BrowserPanel({
  threadId,
  canTakeOver,
  onError,
  browser,
  handoff,
  activity,
  working,
  stopping,
  focus,
  onDock,
  onStop,
  onClose,
}: {
  threadId: string;
  canTakeOver: boolean;
  onError(message: string): void;
  browser: CurrentBrowser | null;
  handoff: boolean;
  activity?: Activity;
  working: boolean;
  stopping: boolean;
  focus: boolean;
  onDock(element: HTMLElement | null): void;
  onStop(): void;
  onClose(): void;
}) {
  useInterfaceLanguage();
  const root = useRef<HTMLElement>(null);
  const close = useRef(onClose);
  close.current = onClose;
  useEffect(() => {
    const keydown = (event: KeyboardEvent) => {
      const target = event.target as Node;
      if (
        event.key !== 'Escape' ||
        event.defaultPrevented ||
        event.isComposing ||
        (target !== document.body && !root.current?.contains(target))
      )
        return;
      event.preventDefault();
      close.current();
    };
    window.addEventListener('keydown', keydown);
    return () => window.removeEventListener('keydown', keydown);
  }, []);
  return (
    <aside
      ref={root}
      id="browser-panel"
      className="artifact-drawer browser-panel"
      aria-label={uiText('browser.panel')}
    >
      <div className="artifact-drawer-panel">
        <header className="artifact-drawer-header">
          <div className="artifact-drawer-title">
            <h2 dir="auto">{uiText('browser.panel')}</h2>
          </div>
          <div className="artifact-drawer-actions">
            {working && (
              <Button
                variant="ghost"
                size="sm"
                disabled={stopping}
                aria-label={uiText('browser.stop_it')}
                onClick={onStop}
              >
                {uiText('browser.stop')}
              </Button>
            )}
            <Button
              variant="ghost"
              size="icon"
              autoFocus={focus}
              aria-label={uiText('common.close')}
              title={uiText('common.close')}
              onClick={onClose}
            >
              <X size={16} />
            </Button>
          </div>
        </header>
        <div className="browser-panel-body">
          {handoff ? (
            <div ref={onDock} />
          ) : (
            <>
              {activity && <LiveLine item={activity} quiet={false} history={false} />}
              {canTakeOver && (
                <TakeOverButton
                  key={threadId}
                  threadId={threadId}
                  working={working}
                  onError={onError}
                />
              )}
              <BrowserScreen
                threadId={threadId}
                data={browser ? { currentBrowser: browser } : null}
              />
            </>
          )}
        </div>
      </div>
    </aside>
  );
}
