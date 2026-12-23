import { useState } from 'react';
import { KeepOutList } from './keep-out-list';
import { Switch } from './check-controls';
import { SettingRow } from './setting-row';
import { Notice } from './ui';
import { api, errorMessage } from '../lib/api';
import { usePageData } from '../hooks/use-page-data';
import { savePreferences } from '../lib/preferences';
import type { AccountPreferences } from '../../shared/account';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

type KeepOut = { available: boolean; paths: string[] };
const path = '/api/local-files/keep-out';

export function LocalFilesSettings() {
  useInterfaceLanguage();
  const { data, update } = usePageData<KeepOut>(path);
  const { data: preferences, error: loadError } =
    usePageData<AccountPreferences>('/api/preferences');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  if (!data?.available) return null;

  async function setEnabled(localFilesEnabled: boolean) {
    setBusy(true);
    setError('');
    try {
      await savePreferences({ localFilesEnabled });
    } catch (failure) {
      setError(errorMessage(failure));
    } finally {
      setBusy(false);
    }
  }

  async function letIn(folder: string) {
    setBusy(true);
    setError('');
    try {
      const saved = await api<KeepOut>(path, {
        method: 'DELETE',
        body: JSON.stringify({ path: folder }),
      });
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
        label={uiText('computer.local_file_access')}
        description={uiText('computer.let_nod_work_with_files')}
      >
        <Switch
          checked={preferences?.localFilesEnabled ?? false}
          disabled={busy || !preferences}
          aria-label={uiText('computer.local_file_access')}
          onCheckedChange={(enabled) => void setEnabled(enabled)}
        />
      </SettingRow>
      {!!data.paths.length && (
        <KeepOutList
          title={uiText('computer.kept_out_of_local_files')}
          hint={uiText('computer.nod_never_opens_or_changes')}
          items={data.paths}
          removeLabel={(folder) => uiText('computer.let_nod_into_again', { folder })}
          disabled={busy}
          onRemove={(folder) => void letIn(folder)}
        />
      )}
      {error && <Notice onDismiss={() => setError('')}>{error}</Notice>}
      {loadError && <Notice>{loadError}</Notice>}
    </section>
  );
}
