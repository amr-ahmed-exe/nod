import { useState } from 'react';
import { Switch } from './check-controls';
import { SettingRow } from './setting-row';
import { Notice } from './ui';
import { errorMessage } from '../lib/api';
import { usePageData } from '../hooks/use-page-data';
import { savePreferences } from '../lib/preferences';
import type { AccountPreferences } from '../../shared/account';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

export function ApprovalCheckSettings() {
  useInterfaceLanguage();
  const { data: preferences, error: loadError } =
    usePageData<AccountPreferences>('/api/preferences');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');

  async function setEnabled(approvalCheck: boolean) {
    setBusy(true);
    setError('');
    try {
      await savePreferences({ approvalCheck });
    } catch (failure) {
      setError(errorMessage(failure));
    } finally {
      setBusy(false);
    }
  }

  const unavailable = preferences?.approvalCheckAvailable === false;
  const checked = preferences?.approvalCheck ?? false;

  return (
    <section className="account-region">
      <SettingRow
        label={uiText('settings.fewer_cards')}
        description={
          unavailable
            ? `${uiText('settings.fewer_cards_how')} ${uiText('settings.fewer_cards_model')}`
            : uiText('settings.fewer_cards_how')
        }
      >
        <Switch
          checked={checked}
          disabled={busy || !preferences || (unavailable && !checked)}
          aria-label={uiText('settings.fewer_cards')}
          onCheckedChange={(enabled) => void setEnabled(enabled)}
        />
      </SettingRow>
      {error && <Notice onDismiss={() => setError('')}>{error}</Notice>}
      {loadError && <Notice>{loadError}</Notice>}
    </section>
  );
}
