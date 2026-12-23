import { useEffect, useState } from 'react';
import { Button } from './controls';
import { errorMessage } from '../lib/api';
import {
  desktopFileAction,
  subscribeDesktopFileSaved,
  type DesktopFileSaved,
} from '../lib/desktop';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

export function FileSavedToast() {
  useInterfaceLanguage();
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
      aria-label={uiText('common.download')}
      data-analytics-private
    >
      <div className="desktop-update-toast-content">
        <strong>
          {saved.ok
            ? uiText('shell.saved_to_downloads', { name: saved.name })
            : uiText('shell.nod_could_not_save_the')}
        </strong>
        {!saved.ok && <p role="alert">{saved.message}</p>}
        {note && <p>{note}</p>}
        <div className="desktop-update-toast-actions">
          {saved.ok && (
            <>
              <Button type="button" size="sm" onClick={() => act(saved.key, 'open')}>
                {uiText('common.open')}
              </Button>
              <Button
                type="button"
                variant="secondary"
                size="sm"
                onClick={() => act(saved.key, 'show')}
              >
                {uiText('shell.show_in_folder')}
              </Button>
            </>
          )}
          <Button type="button" variant="ghost" size="sm" onClick={() => setSaved(undefined)}>
            {uiText('common.dismiss')}
          </Button>
        </div>
      </div>
    </aside>
  );
}
