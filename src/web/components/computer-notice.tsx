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
  type DesktopWindow,
} from '../lib/desktop';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

type Bridge = NonNullable<DesktopWindow['nodDesktop']>;

function bridge<K extends 'dismissRuntimeNotice' | 'checkImageUpdate' | 'updateImages'>(
  name: K,
): ReturnType<NonNullable<Bridge[K]>> {
  const call = (window as DesktopWindow).nodDesktop?.[name];
  if (!call) return Promise.reject(new Error(uiText('desktop.setup_unavailable'))) as never;
  return call() as never;
}

export function ComputerNotice() {
  useInterfaceLanguage();
  const [status, setStatus] = useState<DesktopStatus>();
  const [dismissed, setDismissed] = useState<string>();
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState<string>();
  const [offer, setOffer] = useState<{ inUse?: boolean; downloadBytes?: number }>();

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
  if (runtime?.updatingImages || runtime?.updateError || runtime?.olderBrowser) {
    const running = runtime.updatingImages;
    const update = async () => {
      const result = await bridge('updateImages');
      setOffer(result.inUse ? { inUse: true } : undefined);
    };
    const check = async () => {
      const result = await bridge('checkImageUpdate');
      if (result.inUse || result.downloadBytes) setOffer(result);
      else await update();
    };
    return (
      <aside className="desktop-update-toast" role="status" aria-label={uiText('common.private')}>
        <div className="desktop-update-toast-content">
          <strong>{uiText(running ? 'shell.updating' : 'shell.nods')}</strong>
          {running ? (
            <p>
              {runtime.progress != null &&
                new Intl.NumberFormat(undefined, { style: 'percent' }).format(runtime.progress)}
            </p>
          ) : (
            <p>{uiText(runtime.updateError ? 'shell.update_failed' : 'shell.old_missing')}</p>
          )}
          {!running && runtime.updateError && <p>{runtime.updateError}</p>}
          {!running && offer?.inUse && <p role="alert">{uiText('shell.update_busy')}</p>}
          {!running && !!offer?.downloadBytes && (
            <p>
              {uiText('shell.update_size', {
                size: new Intl.NumberFormat(undefined, {
                  style: 'unit',
                  unit: 'megabyte',
                  maximumFractionDigits: 0,
                }).format(offer.downloadBytes / 1_000_000),
              })}
            </p>
          )}
          {failed && <p role="alert">{failed}</p>}
          {!running && (
            <div className="desktop-update-toast-actions">
              <Button
                type="button"
                size="sm"
                disabled={busy}
                onClick={() => act(offer?.downloadBytes ? update : check)}
              >
                {uiText(offer?.downloadBytes ? 'shell.update_download' : 'shell.update_browser')}
              </Button>
              <Button
                type="button"
                variant="ghost"
                size="sm"
                disabled={busy}
                onClick={() => act(() => bridge('dismissRuntimeNotice'))}
              >
                {uiText('common.not_now')}
              </Button>
            </div>
          )}
        </div>
      </aside>
    );
  }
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
