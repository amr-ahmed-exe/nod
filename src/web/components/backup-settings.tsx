import { useState } from 'react';
import { Switch } from './check-controls';
import Select from './select';
import { SettingRow } from './setting-row';
import {
  AlertDialog,
  AlertDialogTrigger,
  Button,
  DialogContent,
  DialogDescription,
  DialogTitle,
  Notice,
} from './ui';
import { api } from '../lib/api';
import { refusal, refusalText, type Refusal } from '../lib/refusal';
import { usePageData } from '../hooks/use-page-data';
import { formatDateTime, useDateFormat } from '../lib/date-format';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

export type Backups = {
  available: boolean;
  enabled?: boolean;
  running?: boolean;
  backups?: { id: string; createdAt: string; kind: string; bytes: number }[];
  failure?: (Refusal & { dismissed: boolean }) | null;
  restore?:
    (Omit<Refusal, 'message'> & { ok: boolean; message: string | null; dismissed: boolean }) | null;
};

export const backupsPath = '/api/backups';

export const failedText = (key: 'backup.failed' | 'backup.restore_failed', reason: Refusal) =>
  uiText(key, { reason: `\u2068${refusalText(reason)}\u2069` });

export function BackupSettings() {
  useInterfaceLanguage();
  const { data, update, error: loadError } = usePageData<Backups>(backupsPath);
  const dates = useDateFormat();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [chosen, setChosen] = useState('');
  const [confirming, setConfirming] = useState(false);
  if (!data?.available) return loadError ? <Notice>{loadError}</Notice> : null;

  const backups = data.backups ?? [];
  const label = (item: (typeof backups)[number]) =>
    uiText('backup.item', {
      time: formatDateTime(item.createdAt, dates),
      size: Math.max(0.1, item.bytes / 1048576).toFixed(1),
    });
  const selected = backups.find((item) => item.id === chosen) ?? backups[0];

  async function send(path: string, method: string, body: object = {}) {
    setBusy(true);
    setError('');
    try {
      const saved = await api<Backups>(path, { method, body: JSON.stringify(body) });
      update(() => saved);
    } catch (failure) {
      setError(refusal(failure));
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="account-region">
      <SettingRow label={uiText('backup.title')} description={uiText('backup.description')}>
        <Switch
          checked={data.enabled ?? false}
          disabled={busy}
          aria-label={uiText('backup.title')}
          onCheckedChange={(enabled) => void send(backupsPath, 'PATCH', { enabled })}
        />
      </SettingRow>
      <p className="field-hint">
        {backups[0] ? uiText('backup.last', { backup: label(backups[0]) }) : uiText('backup.none')}
      </p>
      {data.failure && <Notice>{failedText('backup.failed', data.failure)}</Notice>}
      <div className="account-settings-actions">
        <Button
          variant="outline"
          disabled={busy || data.running}
          onClick={() => void send(backupsPath, 'POST')}
        >
          {busy || data.running ? uiText('backup.working') : uiText('backup.now')}
        </Button>
        <Button
          variant="ghost"
          disabled={busy}
          onClick={() => void send(`${backupsPath}/open`, 'POST')}
        >
          {uiText('backup.open')}
        </Button>
        {selected && (
          <>
            <Select
              aria-label={uiText('backup.choose')}
              value={selected.id}
              onValueChange={setChosen}
              options={backups.map((item) => ({ value: item.id, label: label(item) }))}
            />
            <AlertDialog open={confirming} onOpenChange={setConfirming}>
              <AlertDialogTrigger render={<Button variant="ghost" disabled={busy} />}>
                {uiText('backup.restore')}
              </AlertDialogTrigger>
              <DialogContent className="delete-plan-dialog">
                <DialogTitle>{uiText('backup.confirm_title')}</DialogTitle>
                <DialogDescription>
                  {uiText('backup.confirm', { backup: label(selected) })}
                </DialogDescription>
                <div className="delete-plan-actions">
                  <Button variant="ghost" onClick={() => setConfirming(false)}>
                    {uiText('common.cancel')}
                  </Button>
                  <Button
                    variant="destructive"
                    onClick={() => {
                      setConfirming(false);
                      void send(`${backupsPath}/restore`, 'POST', { id: selected.id });
                    }}
                  >
                    {uiText('backup.restart')}
                  </Button>
                </div>
              </DialogContent>
            </AlertDialog>
          </>
        )}
      </div>
      <p className="field-hint">{uiText('backup.excluded')}</p>
      <p className="field-hint">{uiText('backup.removed')}</p>
      {error && <Notice onDismiss={() => setError('')}>{error}</Notice>}
    </section>
  );
}
