import { useEffect, useMemo, useRef, useState } from 'react';
import {
  browserNotificationStatus,
  dismissBrowserNotifications,
  setBrowserNotifications,
  subscribeBrowserNotifications,
} from '../lib/browser-notifications';
import { errorMessage } from '../lib/api';
import { desktopSettingsAvailable } from '../lib/desktop';
import { sessionStore } from '../lib/session';
import { Switch } from './check-controls';
import { SettingRow } from './setting-row';
import { Button, Notice } from './ui';
import { analyticsForCurrentSession } from '../lib/analytics';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

export function useNotificationChoice(ownerId: string) {
  const [, refresh] = useState(0);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const scope = useMemo(
    () => ({
      active: true,
      pending: false,
      epoch: sessionStore.getSnapshot().epoch,
      consent: browserNotificationStatus(ownerId),
      consentGeneration: 0,
      confirmations: new Set<Notification>(),
    }),
    [ownerId],
  );
  const current = useRef(scope);
  current.current = scope;
  const isCurrent = () =>
    scope.active &&
    current.current === scope &&
    sessionStore.getSnapshot().epoch === scope.epoch &&
    sessionStore.getSnapshot().session?.user?.id === ownerId;
  useEffect(() => {
    scope.active = true;
    setBusy(false);
    setError('');
    const unsubscribe = subscribeBrowserNotifications(ownerId, (revoked) => {
      const consent = browserNotificationStatus(ownerId);
      if (revoked || !consent.enabled) {
        if (revoked || scope.consent.enabled || scope.consent.choice !== consent.choice)
          scope.consentGeneration++;
        for (const notification of scope.confirmations) notification.close();
        scope.confirmations.clear();
      }
      scope.consent = consent;
      refresh((value) => value + 1);
    });
    return () => {
      scope.active = false;
      for (const notification of scope.confirmations) notification.close();
      unsubscribe();
    };
  }, [scope]);
  async function change(enabled: boolean) {
    if (scope.pending || !isCurrent()) return;
    const previous = browserNotificationStatus(ownerId).choice;
    const capture = analyticsForCurrentSession();
    scope.pending = true;
    setBusy(true);
    setError('');
    const consentGeneration = scope.consentGeneration;
    const isAllowed = () => isCurrent() && scope.consentGeneration === consentGeneration;
    try {
      const notification = await setBrowserNotifications(ownerId, enabled, isAllowed);
      const saved = browserNotificationStatus(ownerId).choice;
      if (isCurrent() && saved !== previous && saved === (enabled ? 'enabled' : 'disabled'))
        capture('local_setting_changed', { setting: 'browser_notifications', value: saved });
      if (notification) {
        if (!isAllowed()) notification.close();
        else {
          scope.confirmations.add(notification);
          notification.onclose = () => scope.confirmations.delete(notification);
        }
      }
      if (!enabled) {
        for (const notification of scope.confirmations) notification.close();
        scope.confirmations.clear();
      }
    } catch (cause) {
      if (isCurrent()) setError(errorMessage(cause));
    } finally {
      scope.pending = false;
      if (isCurrent()) setBusy(false);
    }
  }
  function dismiss() {
    if (!isCurrent()) return;
    const previous = browserNotificationStatus(ownerId).choice;
    const capture = analyticsForCurrentSession();
    try {
      dismissBrowserNotifications(ownerId);
      if (previous !== 'dismissed' && browserNotificationStatus(ownerId).choice === 'dismissed')
        capture('local_setting_changed', {
          setting: 'browser_notifications',
          value: 'dismissed',
        });
      setError('');
    } catch (cause) {
      setError(errorMessage(cause));
    }
  }
  return { ...browserNotificationStatus(ownerId), busy, error, change, dismiss };
}

export function BrowserNotificationSettings({ ownerId }: { ownerId: string }) {
  useInterfaceLanguage();
  const choice = useNotificationChoice(ownerId);
  if (desktopSettingsAvailable()) return null;
  return (
    <section className="account-region" aria-label={uiText('common.notifications')}>
      <SettingRow
        label={uiText('common.notifications')}
        description={
          !choice.available
            ? uiText('settings.notifications_need_a_supported_browser')
            : choice.permission === 'denied'
              ? uiText('settings.blocked_by_your_browser_allow')
              : choice.permission === 'default'
                ? uiText('settings.allow_notifications_for_new_replies')
                : choice.enabled
                  ? uiText('settings.new_replies_appear_while_youre')
                  : uiText('settings.get_notified_about_new_replies')
        }
      >
        <Switch
          checked={choice.enabled}
          disabled={choice.busy || !choice.available || choice.permission === 'denied'}
          aria-label={uiText('common.notifications')}
          onCheckedChange={(enabled) => void choice.change(enabled)}
        />
      </SettingRow>
      {choice.enabled && (
        <SettingRow
          label={uiText('common.test_notification')}
          description={uiText('settings.check_that_notifications_reach_you')}
        >
          <Button
            size="sm"
            variant="secondary"
            disabled={choice.busy}
            onClick={() => void choice.change(true)}
          >
            {uiText('settings.send_test_notification')}
          </Button>
        </SettingRow>
      )}
      {choice.error && <Notice>{choice.error}</Notice>}
    </section>
  );
}
