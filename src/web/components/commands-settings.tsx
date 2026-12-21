import { useState } from 'react';
import { Switch } from './check-controls';
import { SettingRow } from './setting-row';
import { Notice } from './ui';
import { errorMessage } from '../lib/api';
import { usePageData } from '../hooks/use-page-data';
import { savePreferences } from '../lib/preferences';
import type { AccountPreferences } from '../../shared/account';

const label = 'Run commands without asking';

export function CommandsSettings() {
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
      <SettingRow
        label={label}
        description="Let Nod run commands in its private computer, not on yours, in work you start, so it can test and fix what it makes. These commands have no internet. Nod still asks when a command needs the internet, or after it reads a website, an email or another app for the same request."
      >
        <Switch
          checked={preferences?.commandsWithoutAsking ?? false}
          disabled={busy || !preferences}
          aria-label={label}
          onCheckedChange={(enabled) => void setEnabled(enabled)}
        />
      </SettingRow>
      {error && <Notice onDismiss={() => setError('')}>{error}</Notice>}
      {loadError && <Notice>{loadError}</Notice>}
    </section>
  );
}
