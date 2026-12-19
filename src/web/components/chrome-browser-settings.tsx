import { useEffect, useState } from 'react';
import { Switch } from './check-controls';
import { SettingRow } from './setting-row';
import { Button, Notice } from './ui';
import { api, errorMessage, post } from '../lib/api';
import { usePageData } from '../hooks/use-page-data';

type Status = {
  available: boolean;
  enabled: boolean;
  running: boolean;
  browsers: string[];
  registered: string[];
  connected: boolean;
  disconnectedByOwner: boolean;
  extensionVersion: string | null;
  profileName: string | null;
  activeHost: string | null;
  extensionFolder: string | null;
  error: string | null;
};
const path = '/api/chrome-browser';
const waitMs = 3000;

function connectionLine(data: Status) {
  if (data.error) return data.error;
  if (data.browsers.length === 0) return 'Google Chrome was not found on this computer.';
  if (data.connected) {
    const version = data.extensionVersion ? `, extension ${data.extensionVersion}` : '';
    return `Connected to ${data.profileName ?? 'Chrome'}${version}.`;
  }
  if (data.disconnectedByOwner) return 'Disconnected. Nod will not use Chrome until you connect.';
  return 'Waiting for the extension. Load it in Chrome with the steps below.';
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
          {!data.connected && (
            <ol className="chrome-steps">
              <li>
                In Chrome, open <code>chrome://extensions</code> and turn on Developer mode.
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
