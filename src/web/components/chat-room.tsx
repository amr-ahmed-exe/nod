import { useState } from 'react';
import { roomLimits, type Room } from '../../shared/rooms';
import { api, errorMessage } from '../lib/api';
import { money } from '../lib/money';
import type { Bot } from '../lib/bots';
import { BotAvatar } from './bot-avatar';
import { Plus, Users, X } from './icons';
import { InlineName } from './inline-name';
import {
  Button,
  Checkbox,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogTitle,
  Field,
  Input,
  Notice,
} from './ui';

function NewRoomDialog({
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

export function RoomList({
  rooms,
  bots,
  activeId,
  onOpen,
}: {
  rooms: Room[];
  bots: Bot[];
  activeId?: string | null;
  onOpen(id: string): void;
}) {
  const [creating, setCreating] = useState(false);
  return (
    <section className="room-list" aria-label="Rooms">
      <div className="room-list-head">
        <span>Rooms</span>
        <Button variant="ghost" size="icon" aria-label="New room" onClick={() => setCreating(true)}>
          <Plus size={14} aria-hidden="true" />
        </Button>
      </div>
      <ul role="list">
        {rooms.map((room) => (
          <li key={room.id}>
            <button
              type="button"
              className="room-row"
              aria-current={room.id === activeId ? 'page' : undefined}
              onClick={() => onOpen(room.id)}
            >
              <Users size={14} aria-hidden="true" />
              <span>{room.name}</span>
            </button>
          </li>
        ))}
      </ul>
      <Dialog open={creating} onOpenChange={setCreating}>
        {creating && (
          <NewRoomDialog
            bots={bots}
            onClose={() => setCreating(false)}
            onCreated={(id) => {
              setCreating(false);
              onOpen(id);
            }}
          />
        )}
      </Dialog>
    </section>
  );
}

export function RoomHeader({
  room,
  bots,
  refresh,
}: {
  room: Room;
  bots: Bot[];
  refresh(): Promise<void>;
}) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const inside = new Set(room.members.map(({ id }) => id));
  const addable = bots.filter((bot) => !inside.has(bot.id));
  async function change(body: { add?: string[]; remove?: string[]; name?: string }) {
    setBusy(true);
    setError('');
    try {
      await api(`/api/rooms/${room.id}`, {
        method: 'PATCH',
        body: JSON.stringify({ revision: room.revision, ...body }),
      });
      await refresh();
    } catch (cause) {
      setError(errorMessage(cause));
    } finally {
      setBusy(false);
    }
  }
  return (
    <div className="chat-room">
      <span className="chat-room-label">Room</span>
      <InlineName value={room.name} label="room name" save={(name) => change({ name })} />
      <ul className="chat-room-chips" role="list" aria-label="Members">
        {room.members.map((member) => {
          const bot = bots.find(({ id }) => id === member.id);
          return (
            <li key={member.id} className="chat-room-chip">
              {bot && <BotAvatar name={bot.name} avatar={bot.avatar} size="sm" />}
              {member.name}
              <Button
                type="button"
                variant="ghost"
                size="icon"
                disabled={busy}
                title={`Remove ${member.name}`}
                aria-label={`Remove ${member.name}`}
                onClick={() => void change({ remove: [member.id] })}
              >
                <X size={14} aria-hidden="true" />
              </Button>
            </li>
          );
        })}
      </ul>
      {addable.length > 0 && room.members.length < roomLimits.members && (
        <select
          className="input chat-room-add"
          aria-label="Add a bot"
          value=""
          disabled={busy}
          onChange={(event) => event.target.value && void change({ add: [event.target.value] })}
        >
          <option value="">Add a bot…</option>
          {addable.map((bot) => (
            <option key={bot.id} value={bot.id}>
              {bot.name}
            </option>
          ))}
        </select>
      )}
      <span className="field-hint">Cost so far: {money(room.costUsd ?? 0)}</span>
      {error && <Notice onDismiss={() => setError('')}>{error}</Notice>}
    </div>
  );
}

export function MessageAgent({
  name,
  agentId,
  bots,
}: {
  name: string;
  agentId?: string;
  bots: Bot[];
}) {
  const bot = bots.find(({ id }) => id === agentId);
  return (
    <span className="message-agent">
      {bot && <BotAvatar name={bot.name} avatar={bot.avatar} size="sm" />}
      {name}
    </span>
  );
}
