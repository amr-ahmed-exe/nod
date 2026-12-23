import { useEffect, useState } from 'react';
import { Button } from './controls';
import {
  chooseDesktopComputerFolder,
  desktopStatus,
  importDesktopRuntime,
  installDesktopWsl,
  resetDesktopComputer,
  retryDesktopComputer,
  subscribeDesktopStatus,
  type DesktopStatus,
} from '../lib/desktop';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

const olderBrowser = 'older-browser';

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
  if (status?.phase === 'ready' && runtime?.phase === 'ready' && runtime.browserImage === 'older')
    return dismissed === olderBrowser ? null : (
      <aside
        className="desktop-update-toast"
        role="status"
        aria-label={uiText('common.private_computer')}
      >
        <div className="desktop-update-toast-content">
          <strong>{uiText('shell.nods_private_browser_is_out')}</strong>
          <p>{uiText('shell.run_the_new_nod_setup')}</p>
          <div className="desktop-update-toast-actions">
            <Button
              type="button"
              variant="ghost"
              size="sm"
              onClick={() => setDismissed(olderBrowser)}
            >
              {uiText('common.not_now')}
            </Button>
          </div>
        </div>
      </aside>
    );
  if (status?.phase !== 'ready' || runtime?.phase !== 'error' || dismissed === message) return null;

  const [label, action] = runtime.needsWsl
    ? [uiText('common.install_wsl'), installDesktopWsl]
    : runtime.needsStorage
      ? [uiText('common.choose_folder'), chooseDesktopComputerFolder]
      : runtime.needsRuntimeArchive
        ? [uiText('shell.choose_runtime_pack'), importDesktopRuntime]
        : [uiText('common.try_again'), retryDesktopComputer];

  const act = (action: () => Promise<unknown>) => {
    setBusy(true);
    setFailed(undefined);
    void action()
      .catch((error: Error) => setFailed(error.message))
      .finally(() => setBusy(false));
  };

  return (
    <aside
      className="desktop-update-toast"
      role="status"
      aria-label={uiText('common.private_computer')}
    >
      <div className="desktop-update-toast-content">
        <strong>{uiText('shell.nods_browser_and_workspace_arent')}</strong>
        <p role="alert">{message}</p>
        <p>{uiText('shell.chat_your_apps_and_schedules')}</p>
        {failed && <p role="alert">{failed}</p>}
        <div className="desktop-update-toast-actions">
          <Button type="button" size="sm" disabled={busy} onClick={() => act(action)}>
            {busy ? uiText('common.please_wait') : label}
          </Button>
          {runtime.needsComputerReset && (
            <Button
              type="button"
              variant="secondary"
              size="sm"
              disabled={busy}
              onClick={() => act(resetDesktopComputer)}
            >
              {uiText('shell.reset_private_computer')}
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
