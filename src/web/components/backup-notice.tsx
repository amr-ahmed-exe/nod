import { useState } from 'react';
import { Button } from './controls';
import { backupsPath, failedText, type Backups } from './backup-settings';
import { usePageData } from '../hooks/use-page-data';
import { api, errorMessage } from '../lib/api';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

export function BackupNotice() {
  useInterfaceLanguage();
  const { data, update } = usePageData<Backups>(backupsPath);
  const [error, setError] = useState('');
  const restore = data?.restore && !data.restore.dismissed ? data.restore : null;
  const failure = data?.failure && !data.failure.dismissed ? data.failure : null;
  if (!restore && !failure) return null;

  async function close() {
    setError('');
    try {
      const saved = await api<Backups>(backupsPath, {
        method: 'PATCH',
        body: JSON.stringify({ dismiss: true }),
      });
      update(() => saved);
    } catch (cause) {
      setError(errorMessage(cause));
    }
  }

  return (
    <aside className="desktop-update-toast" role="status" aria-label={uiText('backup.title')}>
      <div className="desktop-update-toast-content">
        <strong>{uiText('backup.title')}</strong>
        {restore && (
          <p>
            {restore.ok
              ? uiText('backup.restored')
              : failedText('backup.restore_failed', { ...restore, message: restore.message ?? '' })}
          </p>
        )}
        {failure && <p>{failedText('backup.failed', failure)}</p>}
        {error && <p role="alert">{error}</p>}
        <div className="desktop-update-toast-actions">
          <Button type="button" size="sm" onClick={() => void close()}>
            {uiText('common.ok')}
          </Button>
        </div>
      </div>
    </aside>
  );
}
