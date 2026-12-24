import { useEffect, useRef, type ComponentProps } from 'react';
import { ExternalLink } from './icons';
import { NodGlyph } from './motion';
import { ServiceLogo } from './service-logo';
import { Button, Dialog, DialogContent, DialogDescription, DialogTitle } from './ui';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

export type AppSignIn = {
  service: string;
  name: string;
  logoUrl?: string;
  accountLabel?: string;
  url?: string;
  opened: boolean;
  reopened?: boolean;
  pairingConfirmed?: boolean;
  broker?: boolean;
  outcome?: 'connected' | 'cancelled' | 'failed' | 'unavailable';
};

export function AppConnectionDialog({
  signIn,
  opening,
  error,
  onClose,
  onOpened,
  onRetry,
  finalFocus,
  onClosed,
  fallbackOnly = false,
}: {
  signIn?: AppSignIn;
  opening: boolean;
  error?: string;
  onClose(): void;
  onOpened(): void;
  onRetry?(): void;
  finalFocus?: ComponentProps<typeof DialogContent>['finalFocus'];
  onClosed?(): void;
  fallbackOnly?: boolean;
}) {
  useInterfaceLanguage();
  const title = useRef<HTMLHeadingElement>(null);
  const outcome = signIn?.outcome ?? (error ? 'failed' : undefined);
  const connected = outcome === 'connected';
  const recovery = Boolean(outcome && !connected);
  const canOpen = !outcome && signIn?.url && !signIn.opened && !signIn.pairingConfirmed && !opening;
  useEffect(() => {
    if (connected) onClose();
  }, [connected, onClose]);
  const heading =
    outcome === 'unavailable'
      ? uiText('apps.new_link')
      : outcome === 'cancelled'
        ? uiText('apps.sign_in_cancelled')
        : outcome === 'failed'
          ? uiText('apps.sign_in_unfinished')
          : uiText('common.connect', { name: signIn?.name ?? '' });
  const description =
    error ||
    (outcome === 'unavailable'
      ? onRetry
        ? uiText('apps.inactive_retry')
        : uiText('apps.link_gone')
      : outcome === 'cancelled'
        ? uiText('apps.retry_later')
        : outcome === 'failed'
          ? onRetry
            ? uiText('apps.unconfirmed')
            : uiText('apps.ask_new_link')
          : signIn?.reopened && !onRetry
            ? uiText('apps.already_open')
            : signIn?.broker
              ? uiText('apps.finish_window')
              : opening || !signIn?.url
                ? uiText('apps.will_open')
                : uiText('apps.review_access'));
  return (
    <Dialog
      open={Boolean(
        signIn && !connected && (!fallbackOnly || (signIn.url && !signIn.opened && !opening)),
      )}
      onOpenChange={(open) => !open && onClose()}
      onOpenChangeComplete={(open) => !open && onClosed?.()}
      disablePointerDismissal
    >
      <DialogContent className="app-connect-dialog" initialFocus={title} finalFocus={finalFocus}>
        {signIn && (
          <>
            <div className="app-connect-heading" role={recovery ? 'alert' : undefined}>
              <div className="app-connect-flow" aria-hidden="true">
                <span className="app-connect-logo">
                  <NodGlyph size={40} mode={!outcome && opening ? 'bounce' : 'still'} />
                </span>
                <span className="app-connect-route" data-pending={!outcome || undefined}>
                  <span />
                  <span />
                  <span />
                </span>
                <span className="app-connect-logo">
                  <ServiceLogo slug={signIn.service} logoUrl={signIn.logoUrl} size={36} />
                </span>
              </div>
              <DialogTitle ref={title} tabIndex={-1}>
                {heading}
              </DialogTitle>
              {(signIn.accountLabel || recovery) && (
                <p className="app-connect-account" data-analytics-private>
                  {recovery ? `${signIn.name}${signIn.accountLabel ? ' · ' : ''}` : ''}
                  {signIn.accountLabel}
                </p>
              )}
              <DialogDescription>{description}</DialogDescription>
            </div>
            {!outcome && (
              <p className="app-connect-waiting" role="status">
                {opening || !signIn.url
                  ? uiText('apps.preparing')
                  : signIn.opened || signIn.pairingConfirmed
                    ? uiText('apps.waiting')
                    : uiText('apps.ready')}
              </p>
            )}
            <div className="app-connect-actions">
              <Button variant="ghost" onClick={onClose}>
                {recovery ? uiText('common.not_now') : uiText('common.close')}
              </Button>
              {recovery && onRetry ? (
                <Button onClick={onRetry}>{uiText('common.try')}</Button>
              ) : canOpen ? (
                <Button
                  render={
                    <a href={signIn.url} target="_blank" rel="noreferrer" onClick={onOpened} />
                  }
                >
                  {uiText('apps.open_window')} <ExternalLink size={16} aria-hidden="true" />
                </Button>
              ) : !outcome && onRetry && !opening ? (
                <Button variant="outline" onClick={onRetry}>
                  {uiText('common.start')}
                </Button>
              ) : null}
            </div>
          </>
        )}
      </DialogContent>
    </Dialog>
  );
}
