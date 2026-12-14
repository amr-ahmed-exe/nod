import { useState } from 'react';
import { roomLimits } from '../../shared/rooms';
import { api, errorMessage } from '../lib/api';
import type { Bot } from '../lib/bots';
import { BotAvatar } from './bot-avatar';
import { Checkbox } from './check-controls';
import { Plus } from './common-icons';
import { Button, DialogContent, DialogDescription, DialogTitle, Field, Input, Notice } from './ui';

export function NewRoomDialog({
  bots,
  onCreated,
  onClose,
}: {
  bots: Bot[];
  onCreated(id: string): void;
  onClose(): void;
}) {
  const [name, setName] = useState('');
  const [chosen, setChosen] = useState<string[]>([]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  if (!bots.length)
    return (
      <DialogContent className="chat-room-dialog">
        <DialogTitle>New room</DialogTitle>
        <DialogDescription>
          A room is one chat where several of your bots answer you, each in its own voice. It needs
          at least one bot, and you have none yet.
        </DialogDescription>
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
            New bot
          </Button>
        </div>
      </DialogContent>
    );
  return (
    <DialogContent className="chat-room-dialog" aria-describedby={undefined}>
      <DialogTitle>New room</DialogTitle>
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
        <Field label="Name">
          <Input
            value={name}
            maxLength={160}
            required
            onChange={(event) => setName(event.target.value)}
          />
        </Field>
        <fieldset className="chat-room-members">
          <legend>Bots in this room</legend>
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
        <p className="field-hint">
          Each bot answers in its own voice. Only your messages give permission: what one bot writes
          is never an order for another.
        </p>
        {error && <Notice>{error}</Notice>}
        <div className="chat-room-actions">
          <Button type="submit" size="sm" disabled={busy || !name.trim() || !chosen.length}>
            {busy ? 'Creating…' : 'Create room'}
          </Button>
        </div>
      </form>
    </DialogContent>
  );
}
