import { useEffect, useState } from 'react';
import { ArrowUp } from './core-icons';
import { docsPageUrl, projectUrl } from '../../shared/app-links';
import { Button } from './controls';
import {
  desktopUpdateStatus,
  downloadDesktopUpdate,
  dismissDesktopUpdate,
  restartDesktopUpdate,
  retryDesktopUpdate,
  subscribeDesktopUpdateStatus,
  type DesktopUpdateStatus,
} from '../lib/desktop';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

const steps: Partial<Record<DesktopUpdateStatus['phase'], string>> = {
  get checking() {
    return uiText('common.checking');
  },
  get preparing() {
    return uiText('common.preparing');
  },
  get downloading() {
    return uiText('common.downloading');
  },
};

export function DesktopUpdateToast() {
  useInterfaceLanguage();
  const [status, setStatus] = useState<DesktopUpdateStatus>();
  const [pending, setPending] = useState(false);
  const [failed, setFailed] = useState<{ key: string; message: string }>();
  const failure = status?.failure?.dismissed ? undefined : status?.failure;
  const statusKey = `${failure?.id ?? ''}:${status?.readyVersion ?? ''}`;

  useEffect(() => {
    let received = false;
    const unsubscribe = subscribeDesktopUpdateStatus((value) => {
      received = true;
      setStatus(value);
    });
    void desktopUpdateStatus()
      ?.then((value) => {
        if (!received) setStatus(value);
      })
      .catch(() => {});
    return unsubscribe;
  }, []);

  const version = status?.readyVersion ?? '';
  if (!status || (!failure && (!version || version === status.dismissedVersion))) return null;
  const busy = pending || status.checking;
  const step =
    status.phase === 'downloading' && status.progress !== undefined
      ? uiText('common.downloading_2', { progress: status.progress })
      : (steps[status.phase] ?? uiText('common.please_wait'));
  const title = failure
    ? pending
      ? uiText('shell.nod_is_trying_again')
      : {
          checking: uiText('shell.nod_could_not_check_for'),
          preparing: uiText('shell.nod_could_not_prepare_the'),
          downloading: uiText('shell.nod_could_not_download_the'),
          restart: uiText('shell.nod_could_not_restart_to'),
        }[failure.phase]
    : uiText('shell.nod_is_ready', { version });

  return (
    <aside className="desktop-update-toast" role="status" aria-label={uiText('common.nod_update')}>
      <span className="desktop-update-toast-icon" aria-hidden="true">
        <ArrowUp size={14} />
      </span>
      <div className="desktop-update-toast-content">
        <strong>{title}</strong>
        {failure ? (
          !pending && (
            <>
              <p role="alert">{failure.message}</p>
              <p>{uiText('shell.you_can_keep_using_nod')}</p>
            </>
          )
        ) : (
          <p>
            {uiText('shell.nod_will_update_when_you')}{' '}
            <a
              href={`${projectUrl}/releases/tag/nod-v${encodeURIComponent(version)}`}
              target="_blank"
              rel="noreferrer"
            >
              {uiText('common.release_notes')}
            </a>
          </p>
        )}
        {failed?.key === statusKey && <p role="alert">{failed.message}</p>}
        <div className="desktop-update-toast-actions">
          <Button
            type="button"
            size="sm"
            disabled={busy || (!failure && status.phase !== 'ready')}
            onClick={() => {
              setPending(true);
              setFailed(undefined);
              void (failure ? retryDesktopUpdate(failure.id) : restartDesktopUpdate())
                .catch((error) => setFailed({ key: statusKey, message: error.message }))
                .finally(() => setPending(false));
            }}
          >
            {busy
              ? step
              : failure
                ? failure.phase === 'restart'
                  ? uiText('common.retry_restart')
                  : uiText('common.try_again')
                : uiText('shell.restart_to_update')}
          </Button>
          {failure && (
            <Button
              variant="outline"
              size="sm"
              render={
                <a
                  href={docsPageUrl('get-started/install-desktop.mdx')}
                  target="_blank"
                  rel="noreferrer"
                  onClick={(event) => {
                    event.preventDefault();
                    void downloadDesktopUpdate()
                      .then((opened) => (opened ? dismissDesktopUpdate(failure.id) : undefined))
                      .catch((error) => setFailed({ key: statusKey, message: error.message }));
                  }}
                />
              }
            >
              {uiText('common.download_nod')}
            </Button>
          )}
          <Button
            type="button"
            variant="ghost"
            size="sm"
            onClick={() => {
              setFailed(undefined);
              void dismissDesktopUpdate(failure ? failure.id : version).catch((error) =>
                setFailed({ key: statusKey, message: error.message }),
              );
            }}
          >
            {failure ? uiText('common.dismiss') : uiText('common.later')}
          </Button>
        </div>
      </div>
    </aside>
  );
}
