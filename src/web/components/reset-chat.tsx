import { useState } from 'react';
import { RotateCcw } from './common-icons';
import {
  AlertDialog,
  AlertDialogTrigger,
  Button,
  DialogContent,
  DialogDescription,
  DialogTitle,
  Notice,
} from './ui';
import { Tooltip } from './tooltip';
import { errorMessage } from '../lib/api';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

export function ResetChat({ onReset }: { onReset(): Promise<unknown> }) {
  useInterfaceLanguage();
  const [open, setOpen] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  async function reset() {
    setBusy(true);
    setError('');
    try {
      await onReset();
      setOpen(false);
    } catch (cause) {
      setError(errorMessage(cause));
    } finally {
      setBusy(false);
    }
  }
  return (
    <AlertDialog open={open} onOpenChange={(value) => !busy && setOpen(value)}>
      <Tooltip content={uiText('common.reset_2')}>
        <AlertDialogTrigger
          render={
            <Button
              variant="ghost"
              size="icon"
              aria-label={uiText('common.reset_2')}
              onClick={() => setError('')}
            />
          }
        >
          <RotateCcw size={16} />
        </AlertDialogTrigger>
      </Tooltip>
      <DialogContent className="delete-plan-dialog">
        <DialogTitle>{uiText('common.reset_3')}</DialogTitle>
        <DialogDescription>
          {uiText('chat.starts')}
          <span>{uiText('chat.running')}</span>
        </DialogDescription>
        {error && <Notice kind="error">{error}</Notice>}
        <div className="delete-plan-actions">
          <Button variant="ghost" disabled={busy} onClick={() => setOpen(false)}>
            {uiText('common.cancel')}
          </Button>
          <Button variant="destructive" disabled={busy} onClick={() => void reset()}>
            {busy ? uiText('common.resetting') : uiText('common.reset_2')}
          </Button>
        </div>
      </DialogContent>
    </AlertDialog>
  );
}
