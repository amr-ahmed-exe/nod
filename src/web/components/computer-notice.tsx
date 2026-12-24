import { useState } from 'react';
import { Button } from './controls';
import { ImageUpdate, bridge, useDesktopStatus } from './image-update';
import {
  chooseDesktopComputerFolder,
  importDesktopRuntime,
  installDesktopWsl,
  resetDesktopComputer,
  retryDesktopComputer,
} from '../lib/desktop';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

export function ComputerNotice() {
  useInterfaceLanguage();
  const status = useDesktopStatus();
  const [dismissed, setDismissed] = useState<string>();
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState<string>();

  const runtime = status?.runtime;
  const message = runtime?.message ?? '';
  const act = (action: () => Promise<unknown>) => {
    setBusy(true);
    setFailed(undefined);
    void action()
      .catch((error: Error) => setFailed(error.message))
      .finally(() => setBusy(false));
  };
  if (
    runtime?.updatingImages ||
    runtime?.updateError ||
    (runtime?.olderBrowser && runtime.announceOlderBrowser)
  )
    return (
      <aside
        className="desktop-update-toast computer-update-notice"
        role="status"
        aria-label={uiText('common.private')}
      >
        <div className="desktop-update-toast-content">
          <ImageUpdate runtime={runtime} onDismiss={() => bridge('dismissRuntimeNotice')} />
        </div>
      </aside>
    );
  if (status?.phase !== 'ready' || runtime?.phase !== 'error' || dismissed === message) return null;

  const [label, action] = runtime.needsWsl
    ? [uiText('common.install'), installDesktopWsl]
    : runtime.needsStorage
      ? [uiText('common.choose_4'), chooseDesktopComputerFolder]
      : runtime.needsRuntimeArchive
        ? [uiText('shell.choose'), importDesktopRuntime]
        : [uiText('common.try'), retryDesktopComputer];

  return (
    <aside className="desktop-update-toast" role="status" aria-label={uiText('common.private')}>
      <div className="desktop-update-toast-content">
        <strong>{uiText('shell.nods_2')}</strong>
        <p role="alert">{message}</p>
        <p>{uiText('shell.chat')}</p>
        {failed && <p role="alert">{failed}</p>}
        <div className="desktop-update-toast-actions">
          <Button type="button" size="sm" disabled={busy} onClick={() => act(action)}>
            {busy ? uiText('common.please') : label}
          </Button>
          {runtime.needsComputerReset && (
            <Button
              type="button"
              variant="secondary"
              size="sm"
              disabled={busy}
              onClick={() => act(resetDesktopComputer)}
            >
              {uiText('shell.reset')}
            </Button>
          )}
          <Button
            type="button"
            variant="ghost"
            size="sm"
            disabled={busy}
            onClick={() => setDismissed(message)}
          >
            {uiText('common.not_now')}
          </Button>
        </div>
      </div>
    </aside>
  );
}
