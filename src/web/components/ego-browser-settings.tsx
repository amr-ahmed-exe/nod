import { useState } from 'react';
import { Switch } from './check-controls';
import { SettingRow } from './setting-row';
import { Notice } from './ui';
import { api, errorMessage } from '../lib/api';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';
import { usePageData } from '../hooks/use-page-data';

type Status = { available: boolean; enabled: boolean; path: string | null };
const path = '/api/ego-browser';

export function EgoBrowserSettings() {
  useInterfaceLanguage();
  const { data, error: loadError, update } = usePageData<Status>(path);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  if (!data?.available) return loadError ? <Notice>{loadError}</Notice> : null;
  const label = uiText('ego.label');

  async function save(enabled: boolean) {
    setBusy(true);
    setError('');
    try {
      const saved = await api<Status>(path, {
        method: 'PATCH',
        body: JSON.stringify({ enabled }),
      });
      update(() => saved);
    } catch (failure) {
      setError(errorMessage(failure));
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="account-region" dir="auto">
      <SettingRow label={label} description={uiText('ego.description')}>
        <Switch
          checked={data.enabled}
          disabled={busy}
          aria-label={label}
          onCheckedChange={(enabled) => void save(enabled)}
        />
      </SettingRow>
      {data.path && (
        <p className="field-hint">
          {uiText('ego.found')} <code dir="ltr">{data.path}</code>
        </p>
      )}
      {error && <Notice onDismiss={() => setError('')}>{error}</Notice>}
    </section>
  );
}
