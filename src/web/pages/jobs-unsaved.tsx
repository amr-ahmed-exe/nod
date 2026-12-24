import { createContext, useCallback, useContext, useEffect, useRef, useState } from 'react';
import { AlertDialog, Button, DialogContent, DialogTitle } from '../components/ui';
import { uiText } from '../lib/chat-language';
import { guardNavigation } from '../lib/navigation';
import { isSettingsPage } from '../lib/settings-sections';

type Mark = (id: string, unsaved: boolean) => void;
export const UnsavedJobs = createContext<Mark>(() => {});

export function useUnsaved(id: string, unsaved: boolean) {
  const mark = useContext(UnsavedJobs);
  useEffect(() => {
    if (!unsaved) return;
    mark(id, true);
    return () => mark(id, false);
  }, [mark, id, unsaved]);
}

export function useUnsavedJobs() {
  const [ids, setIds] = useState<readonly string[]>([]);
  const [leave, setLeave] = useState<(() => void) | null>(null);
  const current = useRef(ids);
  current.current = ids;
  const left = useRef(false);
  const mark = useCallback<Mark>(
    (id, unsaved) =>
      setIds((before) => [...before.filter((entry) => entry !== id), ...(unsaved ? [id] : [])]),
    [],
  );
  useEffect(() => {
    const unload = (event: BeforeUnloadEvent) => {
      if (current.current.length) event.preventDefault();
    };
    window.addEventListener('beforeunload', unload);
    const stop = guardNavigation((path, proceed) => {
      const page = path.split(/[?#]/, 1)[0]!;
      if (!page || page === '/jobs' || isSettingsPage(page)) return true;
      if (left.current || !current.current.length) return true;
      setLeave(() => proceed);
      return false;
    });
    return () => {
      window.removeEventListener('beforeunload', unload);
      stop();
    };
  }, []);
  return {
    ids,
    mark,
    dialog: (
      <AlertDialog open={leave !== null} onOpenChange={(open) => !open && setLeave(null)}>
        <DialogContent>
          <DialogTitle>{uiText('jobs.leave_title')}</DialogTitle>
          <p className="field-hint">{uiText('jobs.leave_body')}</p>
          <div className="dialog-actions">
            <Button variant="ghost" onClick={() => setLeave(null)}>
              {uiText('common.keep_3')}
            </Button>
            <Button
              variant="destructive"
              onClick={() => {
                left.current = true;
                setLeave(null);
                leave?.();
              }}
            >
              {uiText('jobs.leave')}
            </Button>
          </div>
        </DialogContent>
      </AlertDialog>
    ),
  };
}
