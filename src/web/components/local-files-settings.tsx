import { useState } from 'react';
import { KeepOutList } from './keep-out-list';
import { Button, Input, Notice, Switch } from './ui';
import { api, errorMessage } from '../lib/api';
import { usePageData } from '../hooks/use-page-data';
import { savePreferences } from '../lib/preferences';
import type { AccountPreferences } from '../../shared/account';

type KeepOut = { available: boolean; paths: string[] };
type Trashed = {
  id: string;
  name: string;
  folder: string;
  path: string;
  size: number;
  trashedAt: string;
};
type TrashState = { items: Trashed[] };
const path = '/api/local-files/keep-out';
const trashPath = '/api/local-files/trash';

function sizeLabel(size: number) {
  if (size < 1024) return `${size} bytes`;
  if (size < 1024 * 1024) return `${(size / 1024).toFixed(1)} KB`;
  return `${(size / 1024 / 1024).toFixed(1)} MB`;
}

function dateLabel(value: string) {
  const date = new Date(value);
  return Number.isNaN(date.getTime()) ? 'Unknown time' : date.toLocaleString();
}

export function LocalFilesSettings() {
  const { data, update } = usePageData<KeepOut>(path);
  const {
    data: trash,
    error: trashError,
    refresh: refreshTrash,
  } = usePageData<TrashState>(trashPath);
  const { data: preferences, error: loadError } =
    usePageData<AccountPreferences>('/api/preferences');
  const [busy, setBusy] = useState(false);
  const [draft, setDraft] = useState('');
  const [erasing, setErasing] = useState('');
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

  async function keepOut(folder: string) {
    setBusy(true);
    setError('');
    try {
      const saved = await api<KeepOut>(path, {
        method: 'POST',
        body: JSON.stringify({ path: folder }),
      });
      update(() => saved);
      setDraft('');
    } catch (failure) {
      setError(errorMessage(failure));
    } finally {
      setBusy(false);
    }
  }

  async function restore(id: string) {
    setBusy(true);
    setError('');
    try {
      await api(`${trashPath}/${encodeURIComponent(id)}/restore`, { method: 'POST', body: '{}' });
      setErasing('');
      await refreshTrash();
    } catch (failure) {
      setError(errorMessage(failure));
    } finally {
      setBusy(false);
    }
  }

  async function erase(id: string) {
    setBusy(true);
    setError('');
    try {
      await api(`${trashPath}/${encodeURIComponent(id)}`, { method: 'DELETE' });
      setErasing('');
      await refreshTrash();
    } catch (failure) {
      setError(errorMessage(failure));
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="account-region">
      <div className="account-preference-row">
        <span>Local file access</span>
        <Switch
          checked={preferences?.localFilesEnabled ?? false}
          disabled={busy || !preferences}
          aria-label="Local file access"
          onCheckedChange={(enabled) => void setEnabled(enabled)}
        />
      </div>
      <p className="field-hint">
        Let Nod list, read, copy, move, trash, save, create folders, write and edit files in
        Desktop, Documents and Downloads in work you start. A file it trashes or replaces stays
        below until you restore it or delete it forever.
      </p>
      <form
        className="local-files-keep-out-add"
        onSubmit={(event) => {
          event.preventDefault();
          const folder = draft.trim();
          if (folder) void keepOut(folder);
        }}
      >
        <Input
          value={draft}
          aria-label="Folder to keep Nod out of"
          placeholder="C:/Users/you/Documents/Taxes"
          disabled={busy}
          onChange={(event) => setDraft(event.target.value)}
        />
        <Button type="submit" size="sm" variant="outline" disabled={busy || !draft.trim()}>
          Keep out
        </Button>
      </form>
      {!!data.paths.length && (
        <KeepOutList
          title="Kept out of local files"
          hint="Nod never opens or changes anything in these folders. You can remove one here."
          items={data.paths}
          removeLabel={(folder) => `Let Nod into ${folder} again`}
          disabled={busy}
          onRemove={(folder) => void letIn(folder)}
        />
      )}
      <div className="account-preference-row">
        <span>Trash</span>
      </div>
      <p className="field-hint">
        Files Nod moved to its trash. Restoring puts one back in the folder it came from; delete
        forever can't be undone.
      </p>
      {trash?.items.length ? (
        trash.items.map((item) => (
          <div className="account-preference-row local-files-trash-row" key={item.id}>
            <span className="local-files-trash-file">
              <strong className="local-files-keep-out">{item.name}</strong>
              <span className="field-hint">
                {item.path} - {sizeLabel(item.size)} - {dateLabel(item.trashedAt)}
              </span>
            </span>
            <span className="local-files-trash-actions">
              {erasing === item.id ? (
                <>
                  <Button
                    type="button"
                    size="sm"
                    variant="destructive"
                    disabled={busy}
                    aria-label={`Delete ${item.name} forever`}
                    onClick={() => void erase(item.id)}
                  >
                    Delete forever
                  </Button>
                  <Button
                    type="button"
                    size="sm"
                    variant="ghost"
                    disabled={busy}
                    aria-label={`Keep ${item.name} in the trash`}
                    onClick={() => setErasing('')}
                  >
                    Cancel
                  </Button>
                </>
              ) : (
                <>
                  <Button
                    type="button"
                    size="sm"
                    variant="outline"
                    disabled={busy}
                    aria-label={`Restore ${item.name}`}
                    onClick={() => void restore(item.id)}
                  >
                    Restore
                  </Button>
                  <Button
                    type="button"
                    size="sm"
                    variant="ghost"
                    disabled={busy}
                    aria-label={`Delete ${item.name} forever`}
                    onClick={() => setErasing(item.id)}
                  >
                    Delete forever
                  </Button>
                </>
              )}
            </span>
          </div>
        ))
      ) : (
        <p className="field-hint">The trash is empty.</p>
      )}
      {error && <Notice onDismiss={() => setError('')}>{error}</Notice>}
      {trashError && <Notice>{trashError}</Notice>}
      {loadError && <Notice>{loadError}</Notice>}
    </section>
  );
}
