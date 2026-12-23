import { useState } from 'react';
import { api, errorMessage } from '../lib/api';
import { botsChanged, toast, type Bot } from '../lib/bots';
import { Button, Dialog, DialogContent, DialogDescription, DialogTitle, Notice } from './ui';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

async function removeBot(id: string) {
  await api(`/api/bots/${id}`, { method: 'DELETE' });
  botsChanged();
}

export function RemoveBotDialog({ bot, onClose }: { bot: Bot; onClose(): void }) {
  useInterfaceLanguage();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  async function remove() {
    setBusy(true);
    setError('');
    try {
      await removeBot(bot.id);
      toast(uiText('common.removed', { name: bot.name }));
      onClose();
    } catch (cause) {
      setError(errorMessage(cause));
      setBusy(false);
    }
  }
  return (
    <Dialog open onOpenChange={(next) => !next && !busy && onClose()}>
      <DialogContent className="delete-plan-dialog">
        <DialogTitle>{uiText('common.remove_3', { name: bot.name })}</DialogTitle>
        <DialogDescription>{uiText('bots.stops_its_chat_and_work')}</DialogDescription>
        {error && <Notice kind="error">{error}</Notice>}
        <div className="delete-plan-actions">
          <Button variant="ghost" disabled={busy} onClick={onClose}>
            {uiText('common.cancel')}
          </Button>
          <Button variant="destructive" disabled={busy} onClick={() => void remove()}>
            {busy ? uiText('common.removing') : uiText('common.remove_4')}
          </Button>
        </div>
      </DialogContent>
    </Dialog>
  );
}
