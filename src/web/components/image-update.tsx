import { useEffect, useState } from 'react';
import { Button } from './controls';
import {
  desktopRuntimeAvailable,
  desktopStatus,
  subscribeDesktopStatus,
  type DesktopStatus,
  type DesktopWindow,
} from '../lib/desktop';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

type Bridge = NonNullable<DesktopWindow['nodDesktop']>;
type Runtime = NonNullable<DesktopStatus['runtime']>;
type Failure = NonNullable<Runtime['updateError']>;

export function bridge<
  K extends 'dismissRuntimeNotice' | 'checkImageUpdate' | 'updateImages' | 'cancelImageUpdate',
>(name: K): ReturnType<NonNullable<Bridge[K]>> {
  const call = (window as DesktopWindow).nodDesktop?.[name];
  if (!call) return Promise.reject(new Error(uiText('desktop.setup_unavailable'))) as never;
  return call() as never;
}

export function useDesktopStatus() {
  const [status, setStatus] = useState<DesktopStatus>();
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
  return status;
}

const megabytes = (bytes: number) =>
  new Intl.NumberFormat(undefined, {
    style: 'unit',
    unit: 'megabyte',
    maximumFractionDigits: 0,
  }).format(bytes / 1_000_000);

function failureReason({ reason, neededBytes }: Failure) {
  if (reason === 'space')
    return uiText('shell.update_reason_space', { size: megabytes(neededBytes ?? 0) });
  return uiText(`shell.update_reason_${reason}`);
}

export function ImageUpdate({
  runtime,
  onDismiss,
}: {
  runtime: Runtime;
  onDismiss?: () => Promise<unknown>;
}) {
  useInterfaceLanguage();
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState<string>();
  const [size, setSize] = useState<number>();
  const act = (action: () => Promise<unknown>) => {
    setBusy(true);
    setFailed(undefined);
    void action()
      .catch((error: Error) => setFailed(error.message))
      .finally(() => setBusy(false));
  };
  const update = async () => {
    setSize(undefined);
    await bridge('updateImages');
  };
  const check = async () => {
    const result = await bridge('checkImageUpdate');
    if (result.downloadBytes) setSize(result.downloadBytes);
    else if (!result.failed) await update();
  };
  const step = runtime.updatingImages ? (runtime.updateStep ?? 'downloading') : undefined;
  const failure = step ? undefined : runtime.updateError;

  return (
    <>
      <strong>
        {step === 'downloading'
          ? uiText('shell.update_downloading', {
              percent: new Intl.NumberFormat(undefined, { style: 'percent' }).format(
                runtime.updateProgress ?? 0,
              ),
            })
          : step === 'waiting'
            ? uiText('shell.update_waiting')
            : uiText(step ? 'shell.updating' : 'shell.nods')}
      </strong>
      {step ? (
        <p>
          {uiText(
            step === 'downloading'
              ? 'shell.update_usable'
              : step === 'waiting'
                ? 'shell.update_waiting_hint'
                : 'shell.update_installing',
          )}
        </p>
      ) : (
        <p>
          {uiText(
            !failure
              ? 'shell.old_missing'
              : failure.reason === 'same'
                ? 'shell.update_none'
                : 'shell.update_failed',
          )}
        </p>
      )}
      {failure && <p role="alert">{failureReason(failure)}</p>}
      {failure?.detail && (
        <p role="alert" dir="auto">
          {failure.detail}
        </p>
      )}
      {!step && !!size && <p>{uiText('shell.update_size', { size: megabytes(size) })}</p>}
      {failed && <p role="alert">{failed}</p>}
      <div className="desktop-update-toast-actions">
        {!step && (
          <Button
            type="button"
            size="sm"
            disabled={busy}
            onClick={() => act(size ? update : check)}
          >
            {uiText(size ? 'shell.update_download' : 'shell.update_browser')}
          </Button>
        )}
        {(step === 'downloading' || step === 'waiting') && (
          <Button
            type="button"
            variant="secondary"
            size="sm"
            onClick={() => {
              setFailed(undefined);
              void bridge('cancelImageUpdate').catch((error: Error) => setFailed(error.message));
            }}
          >
            {uiText('common.cancel')}
          </Button>
        )}
        {!step && onDismiss && (
          <Button
            type="button"
            variant="ghost"
            size="sm"
            disabled={busy}
            onClick={() => act(onDismiss)}
          >
            {uiText('common.not_now')}
          </Button>
        )}
      </div>
    </>
  );
}

export function PrivateBrowserSettings() {
  useInterfaceLanguage();
  const runtime = useDesktopStatus()?.runtime;
  if (
    !desktopRuntimeAvailable() ||
    !(runtime?.olderBrowser || runtime?.updatingImages || runtime?.updateError)
  )
    return null;
  return (
    <section
      className="account-region desktop-update-toast-content"
      style={{ paddingBottom: 14 }}
      role="status"
    >
      <ImageUpdate runtime={runtime} />
    </section>
  );
}
