import { useState } from 'react';
import { Switch } from './check-controls';
import { SettingRow } from './setting-row';
import { Notice } from './ui';
import { errorMessage } from '../lib/api';
import { usePageData } from '../hooks/use-page-data';
import { savePreferences } from '../lib/preferences';
import type { AccountPreferences } from '../../shared/account';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

const label = () => uiText('computer.run_commands');

export function CommandsSettings() {
  useInterfaceLanguage();
  const { data: preferences, error: loadError } =
    usePageData<AccountPreferences>('/api/preferences');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');

  async function setEnabled(commandsWithoutAsking: boolean) {
    setBusy(true);
    setError('');
    try {
      await savePreferences({ commandsWithoutAsking });
    } catch (failure) {
      setError(errorMessage(failure));
    } finally {
      setBusy(false);
    }
  }

  if (preferences?.commandsAvailable === false) return null;

  return (
    <section className="account-region">
      <SettingRow label={label()} description={uiText('computer.let_nod_run_commands_in')}>
        <Switch
          checked={preferences?.commandsWithoutAsking ?? false}
          disabled={busy || !preferences}
          aria-label={label()}
          onCheckedChange={(enabled) => void setEnabled(enabled)}
        />
      </SettingRow>
      {error && <Notice onDismiss={() => setError('')}>{error}</Notice>}
      {loadError && <Notice>{loadError}</Notice>}
    </section>
  );
}
