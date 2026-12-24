import { lazy, Suspense, useState } from 'react';
import { roomLimits, type Room } from '../../shared/rooms';
import { api, errorMessage } from '../lib/api';
import { money } from '../lib/money';
import type { Bot } from '../lib/bots';
import { BotAvatar } from './bot-avatar';
import { Plus, Users, X } from './common-icons';
import { InlineName } from './inline-name';
import { Button, Dialog, DialogContent, DialogTitle, Loading, Notice } from './ui';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

const NewRoomDialog = lazy(() =>
  import('./new-room-dialog').then((m) => ({ default: m.NewRoomDialog })),
);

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
  useInterfaceLanguage();
  const [creating, setCreating] = useState(false);
  return (
    <section className="room-list" aria-label={uiText('common.rooms')}>
      <div className="room-list-head">
        <span>{uiText('common.rooms')}</span>
        <Button
          variant="ghost"
          size="icon"
          aria-label={uiText('common.new_8')}
          onClick={() => setCreating(true)}
        >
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
              <span className="room-mark">
                <Users size={14} aria-hidden="true" />
              </span>
              <span className="room-name">{room.name}</span>
            </button>
          </li>
        ))}
      </ul>
      <Dialog open={creating} onOpenChange={setCreating}>
        {creating && (
          <Suspense
            fallback={
              <DialogContent aria-describedby={undefined}>
                <DialogTitle className="sr-only">{uiText('common.loading')}</DialogTitle>
                <Loading />
              </DialogContent>
            }
          >
            <NewRoomDialog
              bots={bots}
              onClose={() => setCreating(false)}
              onCreated={(id) => {
                setCreating(false);
                onOpen(id);
              }}
            />
          </Suspense>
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
  useInterfaceLanguage();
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
      <span className="chat-room-label">{uiText('common.room')}</span>
      <InlineName
        value={room.name}
        label={uiText('common.room_2')}
        save={(name) => change({ name })}
      />
      <ul className="chat-room-chips" role="list" aria-label={uiText('common.members')}>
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
                title={uiText('common.remove_5', { name: member.name })}
                aria-label={uiText('common.remove', { name: member.name })}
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
          aria-label={uiText('bots.add_a')}
          value=""
          disabled={busy}
          onChange={(event) => event.target.value && void change({ add: [event.target.value] })}
        >
          <option value="">{uiText('bots.add_a_2')}</option>
          {addable.map((bot) => (
            <option key={bot.id} value={bot.id}>
              {bot.name}
            </option>
          ))}
        </select>
      )}
      <span className="field-hint">
        {uiText('bots.cost_so', { costUsd: money(room.costUsd ?? 0) })}
      </span>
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
