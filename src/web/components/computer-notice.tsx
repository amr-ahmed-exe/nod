import { useEffect, useState } from 'react';
import { Button } from './controls';
import {
  chooseDesktopComputerFolder,
  desktopStatus,
  downloadDesktopUpdate,
  importDesktopRuntime,
  installDesktopWsl,
  resetDesktopComputer,
  retryDesktopComputer,
  subscribeDesktopStatus,
  type DesktopStatus,
  type DesktopWindow,
} from '../lib/desktop';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

function dismissRuntimeNotice() {
  return (
    (window as DesktopWindow).nodDesktop?.dismissRuntimeNotice?.() ??
    Promise.reject(new Error(uiText('desktop.setup_unavailable')))
  );
}

export function ComputerNotice() {
  useInterfaceLanguage();
  const [status, setStatus] = useState<DesktopStatus>();
  const [dismissed, setDismissed] = useState<string>();
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState<string>();

  useEffect(() => {
    let received = false;
    const unsubscribe = subscribeDesktopStatus((value) => {
      received = true;
      setStatus(value);
    });
    void desktopStatus()
      ?.then((value) => {
        if (!received) setStatus(value);
      })
      .catch(() => {});
    return unsubscribe;
  }, []);

  const runtime = status?.runtime;
  const message = runtime?.message ?? '';
  const act = (action: () => Promise<unknown>) => {
    setBusy(true);
    setFailed(undefined);
    void action()
      .catch((error: Error) => setFailed(error.message))
      .finally(() => setBusy(false));
  };
  const older =
    status?.phase === 'ready' && runtime?.phase === 'ready' ? runtime.runtimeNotice : undefined;
  if (older)
    return (
      <aside className="desktop-update-toast" role="status" aria-label={uiText('common.private')}>
        <div className="desktop-update-toast-content">
          <strong>{uiText('shell.nods')}</strong>
          <p>{uiText('shell.old_missing')}</p>
          <p>{uiText(older === 'reset' ? 'shell.old_reset' : 'shell.old_download')}</p>
          {failed && <p role="alert">{failed}</p>}
          <div className="desktop-update-toast-actions">
            <Button
              type="button"
              size="sm"
              disabled={busy}
              onClick={() =>
                act(older === 'reset' ? resetDesktopComputer : downloadDesktopUpdate)
              }
            >
              {uiText(older === 'reset' ? 'shell.reset' : 'common.download_5')}
            </Button>
            <Button
              type="button"
              variant="ghost"
              size="sm"
              disabled={busy}
              onClick={() => act(dismissRuntimeNotice)}
            >
              {uiText('common.not_now')}
            </Button>
          </div>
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
