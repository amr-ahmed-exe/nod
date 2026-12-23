import { useState } from 'react';
import { Switch } from './check-controls';
import { SettingRow } from './setting-row';
import { Notice } from './ui';
import { api, errorMessage } from '../lib/api';
import { chatText, useChatLanguage } from '../lib/chat-language';
import { usePageData } from '../hooks/use-page-data';

type Status = {
  available: boolean;
  enabled: boolean;
  tools: { id: string; name: string; path: string | null }[];
};
const path = '/api/cli-tools';

export function CliToolsSettings() {
  const language = useChatLanguage();
  const { data, error: loadError, update } = usePageData<Status>(path);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  if (!data?.available) return loadError ? <Notice>{loadError}</Notice> : null;
  const label = chatText(language, 'clitools.label');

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
      <SettingRow label={label} description={chatText(language, 'clitools.description')}>
        <Switch
          checked={data.enabled}
          disabled={busy}
          aria-label={label}
          onCheckedChange={(enabled) => void save(enabled)}
        />
      </SettingRow>
      {data.enabled &&
        data.tools.map((tool) => (
          <p key={tool.id} className="field-hint">
            {chatText(language, tool.path ? 'clitools.found' : 'clitools.missing', {
              name: tool.name,
            })}
            {tool.path && (
              <>
                {' '}
                <code dir="ltr">{tool.path}</code>
              </>
            )}
          </p>
        ))}
      {error && <Notice onDismiss={() => setError('')}>{error}</Notice>}
    </section>
  );
}
