import { useState } from 'react';
import { KeepOutList } from './keep-out-list';
import { Switch } from './check-controls';
import { SettingRow } from './setting-row';
import { Button, Notice } from './ui';
import { api, errorMessage, post } from '../lib/api';
import { usePageData } from '../hooks/use-page-data';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

type Permission = 'granted' | 'denied' | 'not_required' | 'unknown';
type Status = {
  available: boolean;
  platform: string;
  enabled: boolean;
  keptOut: string[];
  permissions: {
    accessibility: Permission;
    screen: Permission;
    ready: boolean;
    sandboxed: boolean;
  };
};
const path = '/api/computer-use';
const permissionText = {
  accessibility: {
    get label() {
      return uiText('common.accessibility');
    },
    get hint() {
      return uiText('computer.lets_nod_read_app_windows');
    },
  },
  screen: {
    get label() {
      return uiText('common.screen_recording');
    },
    get hint() {
      return uiText('computer.lets_nod_take_a_picture');
    },
  },
} as const;

export function ComputerUseSettings() {
  useInterfaceLanguage();
  const { data, error: loadError, update, refresh } = usePageData<Status>(path);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  if (!data)
    return loadError ? (
      <section className="account-region">
        <Notice>{loadError}</Notice>
        <Button variant="secondary" size="sm" onClick={() => void refresh()}>
          {uiText('common.try_again')}
        </Button>
      </section>
    ) : null;
  if (!data.available) return null;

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

  const mac = data.platform === 'darwin';
  const label = mac
    ? uiText('computer.let_nod_use_apps_on')
    : uiText('computer.let_nod_use_apps_on_2');
  const fileManager = mac
    ? 'Finder'
    : data.platform === 'win32'
      ? 'File Explorer'
      : uiText('common.file_managers');
  const permissions = (['accessibility', 'screen'] as const).filter(
    (which) => data.permissions[which] !== 'not_required' && (mac || which === 'accessibility'),
  );

  return (
    <>
      <section className="account-region">
        <SettingRow
          label={label}
          description={uiText('computer.experimental_nod_opens_an_app', { fileManager })}
        >
          <Switch
            checked={data.enabled}
            disabled={busy}
            aria-label={label}
            onCheckedChange={(enabled) =>
              void save(() =>
                api<Status>(path, { method: 'PATCH', body: JSON.stringify({ enabled }) }),
              )
            }
          />
        </SettingRow>
      </section>
      {data.enabled && data.platform === 'linux' && !data.permissions.ready && (
        <section className="account-region">
          <p className="field-hint">
            {data.permissions.sandboxed
              ? uiText('computer.computer_use_doesnt_work_in')
              : uiText('computer.nod_cant_reach_the_accessibility')}
          </p>
        </section>
      )}
      {data.enabled &&
        permissions.map((which) => (
          <section key={which} className="account-region">
            <SettingRow
              label={permissionText[which].label}
              description={
                <>
                  {permissionText[which].hint}
                  {mac && data.permissions[which] !== 'granted' && (
                    <>
                      {uiText('computer.macos_opens_system_settings_privacy')}
                      {which === 'screen' && uiText('computer.if_you_already_turned_it')}
                    </>
                  )}
                </>
              }
            >
              {data.permissions[which] === 'granted' ? (
                <span className="field-hint">{uiText('common.allowed')}</span>
              ) : !mac ? (
                <span className="field-hint">{uiText('common.not_available')}</span>
              ) : (
                <Button
                  variant="secondary"
                  size="sm"
                  disabled={busy}
                  onClick={() => void save(() => post<Status>(`${path}/permission`, { which }))}
                >
                  {uiText('common.allow')}
                </Button>
              )}
            </SettingRow>
          </section>
        ))}
      {data.keptOut.length > 0 && (
        <section className="account-region">
          <KeepOutList
            title={uiText('computer.kept_out_of_computer_use')}
            hint={uiText('computer.nod_never_uses_these_apps')}
            items={data.keptOut}
            removeLabel={(bundle) => uiText('computer.let_nod_use_again', { bundle })}
            disabled={busy}
            onRemove={(bundle) =>
              void save(() =>
                api<Status>(`${path}/keep-out`, {
                  method: 'DELETE',
                  body: JSON.stringify({ bundle }),
                }),
              )
            }
          />
        </section>
      )}
      {error && <Notice onDismiss={() => setError('')}>{error}</Notice>}
    </>
  );
}
