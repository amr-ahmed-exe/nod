import { useEffect, useState } from 'react';
import { Button } from './controls';
import { errorMessage } from '../lib/api';
import {
  desktopFileAction,
  subscribeDesktopFileSaved,
  type DesktopFileSaved,
} from '../lib/desktop';

export function FileSavedToast() {
  const [saved, setSaved] = useState<DesktopFileSaved>();
  const [note, setNote] = useState('');

  useEffect(
    () =>
      subscribeDesktopFileSaved((value) => {
        setNote('');
        setSaved(value);
      }),
    [],
  );

  if (!saved) return null;
  const act = (key: string, action: 'open' | 'show') => {
    setNote('');
    void desktopFileAction(key, action)
      .then((done) => setNote(done.note ?? ''))
      .catch((cause) => setNote(errorMessage(cause)));
  };

  return (
    <aside
      className="desktop-update-toast"
      role="status"
      aria-label="Download"
      data-analytics-private
    >
      <div className="desktop-update-toast-content">
        <strong>
          {saved.ok ? `Saved ${saved.name} to Downloads` : 'Nod could not save the download'}
        </strong>
        {!saved.ok && <p role="alert">{saved.message}</p>}
        {note && <p>{note}</p>}
        <div className="desktop-update-toast-actions">
          {saved.ok && (
            <>
              <Button type="button" size="sm" onClick={() => act(saved.key, 'open')}>
                Open
              </Button>
              <Button
                type="button"
                variant="secondary"
                size="sm"
                onClick={() => act(saved.key, 'show')}
              >
                Show in folder
              </Button>
            </>
          )}
          <Button type="button" variant="ghost" size="sm" onClick={() => setSaved(undefined)}>
            Dismiss
          </Button>
        </div>
      </div>
    </aside>
  );
}
