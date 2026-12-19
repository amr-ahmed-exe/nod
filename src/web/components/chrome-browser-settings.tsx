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

const path = '/api/chrome-browser';
const waitMs = 3000;

function connectionLine(data: Status) {
  const checked = listNames(checkedBrowsers(data));
  switch (connectionState(data)) {
    case 'error':
      return data.error;
    case 'no-browser':
      return 'No supported browser was found on this computer. Nod looks for Google Chrome, Chromium, Microsoft Edge and Brave.';
    case 'connected': {
      const version = data.extensionVersion ? `, extension ${data.extensionVersion}` : '';
      return `Connected to ${data.profileName ?? 'Chrome'}${version}. Checked ${checked}.`;
    }
    case 'disconnected':
      return 'Disconnected. Nod will not use your browser until you connect.';
    case 'not-connecting':
      return `The Nod extension was found in ${checked}, but it is not connected right now. Open chrome://extensions, make sure Nod for Chrome is on, press its reload button, then check again.`;
    default:
      return `Checked ${checked}. The Nod extension has not connected yet. Load it with the steps below.`;
  }
}

export function ChromeBrowserSettings() {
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
        label="Use my own Chrome"
        description="Let Nod work in tabs of your own Chrome, with your sign-ins, in work you start. Nod uses only tabs it opens or a tab you share, and asks on a card before every open, click, typing and key press. Passwords, codes and card numbers are never read or typed."
      >
        <Switch
          checked={data.enabled}
          disabled={busy}
          aria-label="Use my own Chrome"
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
            {data.connected && data.activeHost ? ` Working in ${data.activeHost}.` : ''}
          </p>
          {connectionState(data) === 'not-connecting' && (
            <Button variant="secondary" size="sm" disabled={busy} onClick={() => void refresh()}>
              Check again
            </Button>
          )}
          {!data.connected && (
            <ol className="chrome-steps">
              <li>
                In your browser, open <code>chrome://extensions</code> and turn on Developer mode.
              </li>
              <li>Choose Load unpacked and pick this folder:</li>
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
                Open folder
              </Button>
            </div>
          )}
          {!data.connected && (
            <p className="field-hint">
              Nod connects by itself. Chrome shows a developer-mode notice each time it starts,
              because you load the extension yourself.
            </p>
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
              {data.disconnectedByOwner ? 'Connect' : 'Disconnect'}
            </Button>
          )}
        </>
      )}
      {error && <Notice onDismiss={() => setError('')}>{error}</Notice>}
    </section>
  );
}
