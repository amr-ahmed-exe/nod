import { useState } from 'react';
import { roomLimits } from '../../shared/rooms';
import { api, errorMessage } from '../lib/api';
import type { Bot } from '../lib/bots';
import { BotAvatar } from './bot-avatar';
import { Checkbox } from './check-controls';
import { Plus } from './common-icons';
import { Button, DialogContent, DialogDescription, DialogTitle, Field, Input, Notice } from './ui';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

export function NewRoomDialog({
  bots,
  onCreated,
  onClose,
}: {
  bots: Bot[];
  onCreated(id: string): void;
  onClose(): void;
}) {
  useInterfaceLanguage();
  const [name, setName] = useState('');
  const [chosen, setChosen] = useState<string[]>([]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  if (!bots.length)
    return (
      <DialogContent className="chat-room-dialog">
        <DialogTitle>{uiText('common.new_room')}</DialogTitle>
        <DialogDescription>{uiText('bots.a_room_is_one_chat')}</DialogDescription>
        <div className="chat-room-actions">
          <Button
            type="button"
            size="sm"
            onClick={() => {
              onClose();
              window.dispatchEvent(new Event('nod:new-bot'));
            }}
          >
            <Plus size={16} aria-hidden="true" />
            {uiText('common.new_bot')}
          </Button>
        </div>
      </DialogContent>
    );
  return (
    <DialogContent className="chat-room-dialog" aria-describedby={undefined}>
      <DialogTitle>{uiText('common.new_room')}</DialogTitle>
      <form
        className="chat-room-form"
        onSubmit={(event) => {
          event.preventDefault();
          setBusy(true);
          setError('');
          void api<{ id: string }>('/api/rooms', {
            method: 'POST',
            body: JSON.stringify({ name: name.trim(), bots: chosen }),
          })
            .then(({ id }) => onCreated(id))
            .catch((cause: unknown) => setError(errorMessage(cause)))
            .finally(() => setBusy(false));
        }}
      >
        <Field label={uiText('common.name')}>
          <Input
            value={name}
            maxLength={160}
            required
            onChange={(event) => setName(event.target.value)}
          />
        </Field>
        <fieldset className="chat-room-members">
          <legend>{uiText('bots.bots_in_this_room')}</legend>
          {bots.map((bot) => (
            <label key={bot.id} className="chat-room-choice">
              <Checkbox
                checked={chosen.includes(bot.id)}
                disabled={!chosen.includes(bot.id) && chosen.length >= roomLimits.members}
                onCheckedChange={(checked) =>
                  setChosen((current) =>
                    checked ? [...current, bot.id] : current.filter((id) => id !== bot.id),
                  )
                }
              />
              <BotAvatar name={bot.name} avatar={bot.avatar} size="sm" />
              {bot.name}
            </label>
          ))}
        </fieldset>
        <p className="field-hint">{uiText('bots.each_bot_answers_in_its')}</p>
        {error && <Notice>{error}</Notice>}
        <div className="chat-room-actions">
          <Button type="submit" size="sm" disabled={busy || !name.trim() || !chosen.length}>
            {busy ? uiText('common.creating') : uiText('common.create_room')}
          </Button>
        </div>
      </form>
    </DialogContent>
  );
}
