import { useEffect, useState } from 'react';
import { Switch } from './check-controls';
import { SettingRow } from './setting-row';
import { Button, Notice } from './ui';
import { api, errorMessage, post } from '../lib/api';
import {
  checkedBrowsers,
  connectionState,
  listNames,
  type ChromeStatus as Status,
} from '../lib/chrome-connection';
import { usePageData } from '../hooks/use-page-data';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

const path = '/api/chrome-browser';
const waitMs = 3000;

function connectionLine(data: Status) {
  const checked = listNames(checkedBrowsers(data));
  switch (connectionState(data)) {
    case 'error':
      return data.error;
    case 'no-browser':
      return uiText('computer.no_supported_browser_was_found');
    case 'connected': {
      const version = data.extensionVersion
        ? uiText('computer.extension', { extensionVersion: data.extensionVersion })
        : '';
      return uiText('computer.connected_to_checked', {
        profile: data.profileName ?? 'Chrome',
        version,
        checked,
      });
    }
    case 'disconnected':
      return uiText('computer.disconnected_nod_will_not_use');
    case 'not-connecting':
      return uiText('computer.the_nod_extension_was_found', { checked });
    default:
      return uiText('computer.checked_the_nod_extension_has', { checked });
  }
}

export function ChromeBrowserSettings() {
  useInterfaceLanguage();
  const { data, error: loadError, update, refresh } = usePageData<Status>(path);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const waiting = !!data?.enabled && !data.connected;
  useEffect(() => {
    if (!waiting) return undefined;
    const timer = window.setInterval(() => void refresh(), waitMs);
    return () => window.clearInterval(timer);
  }, [waiting, refresh]);
  if (!data?.available) return loadError ? <Notice>{loadError}</Notice> : null;

  async function save(request: () => Promise<Status>) {
    setBusy(true);
    setError('');
    try {
      const saved = await request();
      update(() => saved);
    } catch (failure) {
      setError(errorMessage(failure));
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="account-region">
      <SettingRow
        label={uiText('computer.use_my_own_chrome')}
        description={uiText('computer.let_nod_work_in_tabs')}
      >
        <Switch
          checked={data.enabled}
          disabled={busy}
          aria-label={uiText('computer.use_my_own_chrome')}
          onCheckedChange={(enabled) =>
            void save(() =>
              api<Status>(path, { method: 'PATCH', body: JSON.stringify({ enabled }) }),
            )
          }
        />
      </SettingRow>
      {data.enabled && (
        <>
          <p className="field-hint" role="status">
            {connectionLine(data)}
            {data.connected && data.activeHost
              ? uiText('computer.working_in', { activeHost: data.activeHost })
              : ''}
          </p>
          {connectionState(data) === 'not-connecting' && (
            <Button variant="secondary" size="sm" disabled={busy} onClick={() => void refresh()}>
              {uiText('common.check_again')}
            </Button>
          )}
          {!data.connected && (
            <ol className="chrome-steps">
              <li>
                {uiText('computer.in_your_browser_open')} <code>chrome://extensions</code>{' '}
                {uiText('computer.and_turn_on_developer_mode')}
              </li>
              <li>{uiText('computer.choose_load_unpacked_and_pick')}</li>
            </ol>
          )}
          {!data.connected && data.extensionFolder && (
            <div className="chrome-folder">
              <code>{data.extensionFolder}</code>
              <Button
                variant="secondary"
                size="sm"
                disabled={busy}
                onClick={() => void save(() => post<Status>(`${path}/open-folder`))}
              >
                {uiText('common.open_folder')}
              </Button>
            </div>
          )}
          {!data.connected && (
            <p className="field-hint">{uiText('computer.nod_connects_by_itself_chrome')}</p>
          )}
          {(data.connected || data.disconnectedByOwner) && (
            <Button
              variant="secondary"
              size="sm"
              disabled={busy}
              onClick={() =>
                void save(() =>
                  post<Status>(`${path}/${data.disconnectedByOwner ? 'connect' : 'disconnect'}`),
                )
              }
            >
              {data.disconnectedByOwner ? uiText('common.connect_2') : uiText('common.disconnect')}
            </Button>
          )}
        </>
      )}
      {error && <Notice onDismiss={() => setError('')}>{error}</Notice>}
    </section>
  );
}
