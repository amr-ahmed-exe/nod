import { useEffect, useRef, useState, useSyncExternalStore } from 'react';
import * as Popover from '@radix-ui/react-popover';
import { agentColors, agentPictureTypes, type Agent, type AgentColor } from '../../shared/agents';
import type { Artifact } from '../../shared/contracts';
import { api, errorMessage } from '../lib/api';
import { cn } from '../lib/utils';
import { Bot, FileImage, Pencil } from './icons';
import { Button, Notice } from './ui';

export type BotLook = Pick<Agent, 'color' | 'imageId'> & { name?: string };

const colorNames: Record<AgentColor, string> = {
  blush: 'Blush',
  rose: 'Rose',
  pink: 'Pink',
  berry: 'Berry',
  mist: 'Mist',
  stone: 'Stone',
  slate: 'Slate',
  ink: 'Ink',
};

const sourceBytes = 20 * 1024 * 1024;

export function botInitials(name?: string) {
  const words = (name ?? '').trim().split(/\s+/).filter(Boolean);
  if (words.length === 0) return '';
  const first = Array.from(words[0]!)[0] ?? '';
  const second = Array.from(words[1] ?? '')[0] ?? '';
  return (first + second).toLocaleUpperCase();
}

export function BotPicture({
  bot,
  size = 'sm',
  className,
}: {
  bot: BotLook;
  size?: 'xs' | 'sm' | 'md' | 'lg' | 'xl' | 'hero';
  className?: string;
}) {
  const [broken, setBroken] = useState<string | null>(null);
  const image = bot.imageId && bot.imageId !== broken ? bot.imageId : null;
  const initials = botInitials(bot.name);
  return (
    <span
      className={cn('bot-picture', className)}
      data-size={size}
      data-color={bot.color}
      aria-hidden="true"
    >
      {image ? (
        <img
          src={`/api/artifacts/${image}`}
          alt=""
          draggable={false}
          onError={() => setBroken(image)}
        />
      ) : initials ? (
        <span className="bot-initials">{initials}</span>
      ) : (
        <Bot size={14} />
      )}
    </span>
  );
}

let shownBots: Agent[] = [];
const botListeners = new Set<() => void>();
const watchBots = (listener: () => void) => {
  botListeners.add(listener);
  return () => void botListeners.delete(listener);
};
const currentBots = () => shownBots;

export function useShownBots(agents: Agent[]) {
  useEffect(() => {
    shownBots = agents;
    for (const listener of botListeners) listener();
  }, [agents]);
}

export function BotName({ name, agentId }: { name: string; agentId?: string }) {
  const bot = useSyncExternalStore(watchBots, currentBots, currentBots).find(
    ({ id }) => id === agentId,
  );
  return (
    <span className="message-agent">
      {bot ? (
        <BotPicture bot={bot} size="xs" />
      ) : (
        <span className="bot-picture" data-size="xs" data-color="mist" aria-hidden="true">
          <Bot size={10} />
        </span>
      )}
      {name}
    </span>
  );
}

async function squared(file: File) {
  const bitmap = await createImageBitmap(file).catch(() => {
    throw new Error('This image could not be read. Choose another PNG, JPEG, WebP or GIF.');
  });
  const side = Math.min(bitmap.width, bitmap.height);
  const size = Math.min(256, side);
  const canvas = document.createElement('canvas');
  canvas.width = size;
  canvas.height = size;
  canvas
    .getContext('2d')
    ?.drawImage(
      bitmap,
      (bitmap.width - side) / 2,
      (bitmap.height - side) / 2,
      side,
      side,
      0,
      0,
      size,
      size,
    );
  bitmap.close();
  const blob = await new Promise<Blob | null>((resolve) => canvas.toBlob(resolve, 'image/png'));
  if (!blob) throw new Error('This image could not be resized. Choose another one.');
  return new File([blob], 'bot-picture.png', { type: 'image/png' });
}

async function uploadPicture(file: File) {
  if (!agentPictureTypes.includes(file.type))
    throw new Error(`Choose a PNG, JPEG, WebP or GIF image, not ${file.type || 'this file'}.`);
  if (file.size > sourceBytes)
    throw new Error(`Choose an image under ${sourceBytes / 1024 / 1024} MB.`);
  const body = new FormData();
  body.append('file', await squared(file));
  return (await api<Artifact>('/api/uploads', { method: 'POST', body })).id;
}

export function PictureEditor({
  value,
  onChange,
}: {
  value: BotLook;
  onChange(value: BotLook): void;
}) {
  const [open, setOpen] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const file = useRef<HTMLInputElement>(null);
  async function upload(chosen: File) {
    setBusy(true);
    setError('');
    try {
      onChange({ ...value, imageId: await uploadPicture(chosen) });
    } catch (cause) {
      setError(errorMessage(cause));
    } finally {
      setBusy(false);
    }
  }
  return (
    <Popover.Root open={open} onOpenChange={setOpen}>
      <Popover.Trigger asChild>
        <button type="button" className="bot-picture-button" aria-label="Change picture">
          <BotPicture bot={value} size="xl" />
          <span className="bot-picture-badge" aria-hidden="true">
            <Pencil size={12} />
          </span>
        </button>
      </Popover.Trigger>
      <Popover.Portal>
        <Popover.Content
          className="menu bot-picture-editor"
          align="start"
          sideOffset={8}
          collisionPadding={12}
        >
          <div className="bot-color-row" role="radiogroup" aria-label="Background">
            {agentColors.map((color) => (
              <button
                key={color}
                type="button"
                role="radio"
                className="bot-color"
                data-color={color}
                aria-checked={value.color === color}
                aria-label={colorNames[color]}
                title={colorNames[color]}
                onClick={() => onChange({ ...value, color })}
              />
            ))}
          </div>
          <div className="bot-picture-upload">
            <Button
              type="button"
              size="sm"
              variant="outline"
              disabled={busy}
              onClick={() => file.current?.click()}
            >
              <FileImage size={16} aria-hidden="true" />
              {busy ? 'Uploading...' : value.imageId ? 'Replace image' : 'Upload image'}
            </Button>
            {value.imageId && (
              <Button
                type="button"
                size="sm"
                variant="ghost"
                disabled={busy}
                onClick={() => onChange({ ...value, imageId: null })}
              >
                Remove image
              </Button>
            )}
            <input
              ref={file}
              type="file"
              hidden
              accept={agentPictureTypes.join(',')}
              onChange={(event) => {
                const chosen = event.target.files?.[0];
                event.target.value = '';
                if (chosen) void upload(chosen);
              }}
            />
          </div>
          <p className="field-hint">
            PNG, JPEG, WebP or GIF. Nod crops it to a square. Without an image, the name shows as
            initials on the background color.
          </p>
          {error && <Notice onDismiss={() => setError('')}>{error}</Notice>}
        </Popover.Content>
      </Popover.Portal>
    </Popover.Root>
  );
}
