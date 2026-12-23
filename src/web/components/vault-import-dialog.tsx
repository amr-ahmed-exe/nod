import { useRef, useState } from 'react';
import type { VaultImportResult } from '../../shared/contracts';
import { parsePasswordCsv, type ImportedLogin } from '../../shared/password-import';
import { api, errorMessage } from '../lib/api';
import { formatNumber } from '../lib/date-format';
import { Button, Dialog, DialogContent, DialogDescription, DialogTitle, Notice } from './ui';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

function logins(count: number) {
  return uiText('vault.logins', { count });
}

export function VaultImportDialog({
  open,
  onOpenChange,
  onImported,
}: {
  open: boolean;
  onOpenChange(open: boolean): void;
  onImported(): void;
}) {
  useInterfaceLanguage();
  const [file, setFile] = useState<{
    name: string;
    logins: ImportedLogin[];
    unreadable: number;
    unusableKeys: number;
  } | null>(null);
  const [unreadable, setUnreadable] = useState(0);
  const [result, setResult] = useState<VaultImportResult | null>(null);
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  const reading = useRef(0);

  function close(next: boolean) {
    if (busy) return;
    if (!next) {
      reading.current++;
      setFile(null);
      setResult(null);
      setUnreadable(0);
      setError('');
    }
    onOpenChange(next);
  }

  async function choose(chosen: File | undefined) {
    const generation = ++reading.current;
    setFile(null);
    setError('');
    if (!chosen) return;
    try {
      const text = await chosen.text();
      if (generation !== reading.current) return;
      setFile({ name: chosen.name, ...parsePasswordCsv(text) });
    } catch (cause) {
      if (generation === reading.current) setError(errorMessage(cause));
    }
  }

  async function submit() {
    if (!file) return;
    setBusy(true);
    setError('');
    try {
      setResult(
        await api<VaultImportResult>('/api/vault/import', {
          method: 'POST',
          body: JSON.stringify({ logins: file.logins }),
        }),
      );
      setUnreadable(file.unreadable);
      setFile(null);
      onImported();
    } catch (cause) {
      setError(errorMessage(cause));
    } finally {
      setBusy(false);
    }
  }

  return (
    <Dialog open={open} onOpenChange={close}>
      <DialogContent className="vault-dialog">
        <DialogTitle>{uiText('common.import_2')}</DialogTitle>
        {result ? (
          <>
            <DialogDescription>
              {[
                uiText('vault.imported', { logins: logins(result.imported) }),
                result.existing
                  ? uiText('vault.already', { count: formatNumber(result.existing) })
                  : '',
                result.skipped + unreadable
                  ? uiText('vault.skipped', { count: formatNumber(result.skipped + unreadable) })
                  : '',
                result.authenticatorKeys
                  ? uiText('vault.with_codes', { count: formatNumber(result.authenticatorKeys) })
                  : '',
              ]
                .filter(Boolean)
                .join(' · ')}
              {uiText('vault.now')}
            </DialogDescription>
            <form
              onSubmit={(event) => {
                event.preventDefault();
                close(false);
              }}
            >
              <Button type="submit" autoFocus>
                {uiText('common.done')}
              </Button>
            </form>
          </>
        ) : (
          <>
            <DialogDescription>{uiText('vault.export_a')}</DialogDescription>
            <form
              onSubmit={(event) => {
                event.preventDefault();
                void submit();
              }}
            >
              <Button variant="outline" render={<label className="vault-import-file" />}>
                {file ? file.name : uiText('common.choose_8')}
                <input
                  type="file"
                  accept=".csv,text/csv"
                  onChange={(event) => void choose(event.target.files?.[0])}
                />
              </Button>
              {file && (
                <p>
                  {[
                    file.logins.length ? logins(file.logins.length) : uiText('vault.no_logins'),
                    file.unreadable
                      ? uiText('vault.unreadable', { count: formatNumber(file.unreadable) })
                      : '',
                    file.unusableKeys
                      ? uiText('vault.unusable_keys', { count: file.unusableKeys })
                      : '',
                  ]
                    .filter(Boolean)
                    .join(' · ')}
                </p>
              )}
              {error && <Notice>{error}</Notice>}
              <Button type="submit" disabled={!file?.logins.length || busy}>
                {uiText('common.import')}
              </Button>
            </form>
          </>
        )}
      </DialogContent>
    </Dialog>
  );
}
