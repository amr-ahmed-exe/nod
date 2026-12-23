import { lazy, Suspense, useState, useEffect, useRef, type ReactNode } from 'react';
import type { Task } from '../../shared/contracts';
import {
  botInstructionsLimit,
  botMemoryModes,
  botNameLimit,
  type BotMemoryMode,
} from '../../shared/bot-profile';
import { defaultBotClayAvatar, parseClayAvatar } from '../../shared/clay-avatar';
import { api, errorMessage } from '../lib/api';
import { botsChanged, toast, type Bot } from '../lib/bots';
import { useClayAvailable } from '../lib/clay-avatar';
import { useModels } from '../hooks/use-models';
import { modelOf } from './model-targets';
import { Pencil, ChevronRight } from './icons';
import { NodAvatar, BotAvatar } from './bot-avatar';
import { ClayAvatarDialog } from './clay-avatar-dialog';
import {
  Button,
  Dialog,
  DialogContent,
  DialogTitle,
  DialogDescription,
  Input,
  Loading,
  Notice,
} from './ui';
import { Tabs } from './tabs';
import { PanelWork, type WorkView } from './bot-work';
import { RemoveBotDialog } from './remove-bot-dialog';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

const EmojiCatalog = lazy(() => import('./emoji-catalog'));
const BotModel = lazy(() =>
  Promise.all([
    import('./model-choices'),
    import.meta.env?.SSR === false && import('./models.css'),
  ]).then(([m]) => ({
    default: m.BotModel,
  })),
);
function NodModelName() {
  useInterfaceLanguage();
  const models = useModels();
  const data = models.data;
  return (
    <>{data ? (modelOf(data, data.selection)?.name ?? uiText('common.model_unavailable')) : '…'}</>
  );
}

async function changeBot(id: string, body: object) {
  const result = await api<Bot>(`/api/bots/${id}`, {
    method: 'PATCH',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify(body),
  });
  botsChanged();
  return result;
}

export function EditBotDialog({ bot, onClose }: { bot: Bot; onClose(): void }) {
  useInterfaceLanguage();
  const available = useClayAvailable();
  const [open, setOpen] = useState(true);
  const [name, setName] = useState(bot.name);
  const [avatar, setAvatar] = useState(bot.avatar);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  async function save(nextName: string, nextAvatar: string) {
    const trimmed = nextName.trim();
    if (busy || !trimmed) return;
    const change = {
      ...(trimmed !== bot.name && { name: trimmed }),
      ...(nextAvatar !== bot.avatar && { avatar: nextAvatar }),
    };
    if (!Object.keys(change).length) {
      setOpen(false);
      onClose();
      return;
    }
    setBusy(true);
    setError('');
    try {
      await changeBot(bot.id, change);
      toast(uiText('common.saved', { trimmed }));
      setOpen(false);
      onClose();
    } catch (cause) {
      setError(errorMessage(cause));
    } finally {
      setBusy(false);
    }
  }
  if (available) {
    return (
      <ClayAvatarDialog
        open={open}
        mode="edit"
        initialName={name}
        avatar={avatar}
        fallbackAvatar={parseClayAvatar(avatar) ?? defaultBotClayAvatar}
        busy={busy}
        error={error}
        onClearError={() => setError('')}
        onOpenChange={(next) => {
          setOpen(next);
          if (!next) onClose();
        }}
        onSubmit={({ name: nextName, avatar: nextAvatar }) => save(nextName, nextAvatar)}
      />
    );
  }
  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        if (busy) return;
        setOpen(next);
        if (!next) onClose();
      }}
    >
      <DialogContent className="new-bot-dialog" aria-describedby={undefined}>
        <DialogTitle>{uiText('common.edit', { name: bot.name })}</DialogTitle>
        <form
          autoComplete="off"
          onSubmit={(event) => {
            event.preventDefault();
            void save(name, avatar);
          }}
        >
          <div className="new-bot-identity">
            <AvatarField name={name.trim() || bot.name} avatar={avatar} onPick={setAvatar} />
            <Input
              aria-label={uiText('common.name')}
              placeholder={uiText('common.name')}
              value={name}
              maxLength={botNameLimit}
              disabled={busy}
              onChange={(event) => {
                setName(event.target.value);
                setError('');
              }}
            />
          </div>
          {error && <Notice kind="error">{error}</Notice>}
          <Button type="submit" disabled={busy || !name.trim()}>
            {busy ? 'Saving...' : uiText('common.save_2')}
          </Button>
        </form>
      </DialogContent>
    </Dialog>
  );
}

async function uploadAvatar(dataUrl: string) {
  const blob = await (await fetch(dataUrl)).blob();
  const body = new FormData();
  body.append(
    'file',
    new File([blob], `avatar.${blob.type.split('/')[1] ?? 'webp'}`, { type: blob.type }),
  );
  return (await api<{ url: string }>('/api/uploads', { method: 'POST', body })).url;
}

function resizedImage(file: File) {
  return new Promise<string>((resolve, reject) => {
    if (!/^image\/(png|jpeg|webp)$/.test(file.type))
      return reject(new Error(uiText('bots.choose_a_png_jpg_or')));
    const url = URL.createObjectURL(file);
    const image = new Image();
    image.onload = () => {
      const size = 256;
      const canvas = document.createElement('canvas');
      canvas.width = size;
      canvas.height = size;
      const context = canvas.getContext('2d')!;
      const side = Math.min(image.naturalWidth, image.naturalHeight);
      context.drawImage(
        image,
        (image.naturalWidth - side) / 2,
        (image.naturalHeight - side) / 2,
        side,
        side,
        0,
        0,
        size,
        size,
      );
      URL.revokeObjectURL(url);
      const webp = canvas.toDataURL('image/webp', 0.86);
      resolve(webp.startsWith('data:image/webp') ? webp : canvas.toDataURL('image/jpeg', 0.86));
    };
    image.onerror = () => {
      URL.revokeObjectURL(url);
      reject(new Error(uiText('bots.this_image_could_not_be')));
    };
    image.src = url;
  });
}

function AvatarMenu({
  onPick,
  onCustomize,
  onClose,
}: {
  onPick(next: string): Promise<unknown> | void;
  onCustomize?(): void;
  onClose(): void;
}) {
  useInterfaceLanguage();
  const [tab, setTab] = useState<'emoji' | 'upload'>('emoji');
  const [busy, setBusy] = useState(false);
  const save = (next: string | Promise<string>, done?: string) => {
    setBusy(true);
    void Promise.resolve(next)
      .then(onPick)
      .then(() => {
        if (done) toast(done);
        onClose();
      })
      .catch((cause) => toast(errorMessage(cause)))
      .finally(() => setBusy(false));
  };
  const available = useClayAvailable();
  return (
    <div className="avatar-menu" role="dialog" aria-label={uiText('common.change_avatar')}>
      {onCustomize && available && (
        <Button
          type="button"
          variant="secondary"
          size="sm"
          onClick={() => {
            onClose();
            onCustomize();
          }}
        >
          {uiText('bots.customize_3d_avatar')}
        </Button>
      )}
      <div className="avatar-tabs" role="tablist">
        {(
          [
            ['emoji', uiText('common.emoji')],
            ['upload', uiText('common.upload')],
          ] as const
        ).map(([key, label]) => (
          <button
            key={key}
            type="button"
            role="tab"
            aria-selected={tab === key}
            onClick={() => setTab(key)}
          >
            {label}
          </button>
        ))}
      </div>
      {tab === 'emoji' ? (
        <div className="avatar-catalog">
          <Suspense fallback={<Loading />}>
            <EmojiCatalog
              autoFocus={false}
              skinTones={false}
              onSelect={(emoji) => !busy && save(emoji)}
            />
          </Suspense>
        </div>
      ) : (
        <div className="avatar-upload">
          <label>
            <input
              type="file"
              accept="image/png,image/jpeg,image/webp"
              hidden
              onChange={(event) => {
                const file = event.target.files?.[0];
                event.target.value = '';
                if (file)
                  save(resizedImage(file).then(uploadAvatar), uiText('common.avatar_updated'));
              }}
            />
            <Button render={<span />} variant="secondary" size="sm">
              {uiText('common.choose_image')}
            </Button>
          </label>
          <span className="avatar-hint">{uiText('bots.png_or_jpg_square_works')}</span>
        </div>
      )}
      <button type="button" className="sr-only" onClick={onClose}>
        {uiText('common.close')}
      </button>
    </div>
  );
}

function AvatarField({
  name,
  avatar,
  status,
  size = 'lg',
  bot,
  onPick,
}: {
  name: string;
  avatar: string;
  status?: Bot['status'];
  bot?: Bot;
  size?: 'lg' | 'hero';
  onPick(next: string): Promise<unknown> | void;
}) {
  useInterfaceLanguage();
  const available = useClayAvailable();
  const [menuOpen, setMenuOpen] = useState(false);
  const [clayOpen, setClayOpen] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const root = useRef<HTMLSpanElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const closeMenu = () => {
    setMenuOpen(false);
    trigger.current?.focus();
  };
  useEffect(() => {
    if (!menuOpen) return;
    const outside = (event: PointerEvent) => {
      if (!root.current?.contains(event.target as Node)) setMenuOpen(false);
    };
    const key = (event: globalThis.KeyboardEvent) => {
      if (event.key !== 'Escape') return;
      event.preventDefault();
      event.stopPropagation();
      closeMenu();
    };
    document.addEventListener('pointerdown', outside, true);
    window.addEventListener('keydown', key, true);
    return () => {
      document.removeEventListener('pointerdown', outside, true);
      window.removeEventListener('keydown', key, true);
    };
  }, [menuOpen]);
  useEffect(() => {
    if (!available && clayOpen && !bot) {
      setClayOpen(false);
      setMenuOpen(true);
    }
  }, [available, clayOpen, bot]);
  const fallback = parseClayAvatar(avatar) ?? defaultBotClayAvatar;
  return (
    <span className="avatar-wrap" ref={root}>
      <button
        ref={trigger}
        type="button"
        className="avatar-button"
        aria-expanded={menuOpen || clayOpen}
        aria-label={uiText('common.change_avatar')}
        onClick={() => {
          if (available) {
            setError('');
            setClayOpen(true);
          } else {
            setMenuOpen((value) => !value);
          }
        }}
        onContextMenu={(event) => {
          if (!available) return;
          event.preventDefault();
          setMenuOpen(true);
        }}
      >
        <BotAvatar
          name={name}
          avatar={avatar}
          status={status}
          size={size}
          paused={!status || status === 'idle'}
        />
        <span className="avatar-edit-badge" aria-hidden="true">
          <Pencil size={11} />
        </span>
      </button>
      {menuOpen && (
        <AvatarMenu
          onPick={onPick}
          onCustomize={() => {
            setError('');
            setClayOpen(true);
          }}
          onClose={closeMenu}
        />
      )}
      {bot
        ? clayOpen && <EditBotDialog bot={bot} onClose={() => setClayOpen(false)} />
        : available && (
            <ClayAvatarDialog
              open={clayOpen}
              mode="edit"
              title={uiText('common.edit', { name })}
              initialName={name}
              canEditName={false}
              avatar={avatar}
              fallbackAvatar={fallback}
              busy={busy}
              error={error}
              onClearError={() => setError('')}
              onOpenChange={setClayOpen}
              onSubmit={async ({ avatar: next }) => {
                setBusy(true);
                setError('');
                try {
                  await onPick(next);
                  toast(uiText('common.avatar_updated'));
                  setClayOpen(false);
                } catch (cause) {
                  setError(errorMessage(cause));
                } finally {
                  setBusy(false);
                }
              }}
            />
          )}
    </span>
  );
}

export function CreateBotDialog({
  initial,
  onCreated,
}: {
  initial: { name: string; avatar: string; clayAvatar: string };
  onCreated(bot: Bot): void;
}) {
  useInterfaceLanguage();
  const available = useClayAvailable();
  const [open, setOpen] = useState(true);
  const [name, setName] = useState(initial.name);
  const [avatar, setAvatar] = useState(initial.avatar);
  const clayAvatar = initial.clayAvatar;
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  const createdBot = useRef(false);
  const nameInput = useRef<HTMLInputElement>(null);
  async function create(nextName: string, nextAvatar: string) {
    if (busy || !nextName.trim()) return;
    setBusy(true);
    setError('');
    try {
      const created = await api<Bot>('/api/bots', {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({ name: nextName, avatar: nextAvatar }),
      });
      botsChanged();
      createdBot.current = true;
      setOpen(false);
      onCreated(created);
    } catch (cause) {
      setError(errorMessage(cause));
    } finally {
      setBusy(false);
    }
  }
  if (available) {
    const fallback = parseClayAvatar(clayAvatar) ?? defaultBotClayAvatar;
    return (
      <ClayAvatarDialog
        open={open}
        mode="create"
        initialName={name}
        avatar={clayAvatar}
        fallbackAvatar={fallback}
        busy={busy}
        error={error}
        onClearError={() => setError('')}
        onOpenChange={setOpen}
        finalFocus={() => !createdBot.current}
        onSubmit={({ name: nextName, avatar: nextAvatar }) => create(nextName, nextAvatar)}
      />
    );
  }
  return (
    <Dialog open={open} onOpenChange={(next) => !busy && setOpen(next)}>
      <DialogContent
        className="new-bot-dialog"
        initialFocus={nameInput}
        aria-describedby={undefined}
        finalFocus={() => !createdBot.current}
      >
        <DialogTitle>{uiText('bots.style_your_nod')}</DialogTitle>
        <form
          autoComplete="off"
          onSubmit={(event) => {
            event.preventDefault();
            void create(name, avatar);
          }}
        >
          <div className="new-bot-identity">
            <AvatarField name={name.trim() || 'A'} avatar={avatar} onPick={setAvatar} />
            <Input
              ref={nameInput}
              aria-label={uiText('common.name')}
              placeholder={uiText('common.name')}
              value={name}
              onFocus={(event) => event.currentTarget.select()}
              maxLength={botNameLimit}
              disabled={busy}
              onChange={(event) => {
                setName(event.target.value);
                setError('');
              }}
            />
          </div>
          {error && <Notice kind="error">{error}</Notice>}
          <Button type="submit" disabled={busy || !name.trim()}>
            {busy ? uiText('common.creating') : uiText('common.create')}
          </Button>
        </form>
      </DialogContent>
    </Dialog>
  );
}

function NameField({ bot }: { bot: Bot }) {
  useInterfaceLanguage();
  const [value, setValue] = useState(bot.name);
  const editing = useRef(false);
  useEffect(() => {
    if (!editing.current) setValue(bot.name);
  }, [bot.name]);
  function commit() {
    if (!editing.current) return setValue(bot.name);
    editing.current = false;
    const next = value.replace(/\s+/g, ' ').trim();
    if (!next || next === bot.name) return setValue(bot.name);
    void changeBot(bot.id, { name: next }).catch((cause) => {
      toast(errorMessage(cause));
      setValue(bot.name);
    });
  }
  return (
    <input
      className="panel-name"
      value={value}
      maxLength={botNameLimit}
      aria-label={uiText('common.name')}
      onFocus={() => (editing.current = true)}
      onChange={(event) => setValue(event.target.value)}
      onBlur={commit}
      onKeyDown={(event) => {
        if (event.key === 'Enter') event.currentTarget.blur();
        if (event.key !== 'Escape') return;
        event.preventDefault();
        editing.current = false;
        setValue(bot.name);
        event.currentTarget.blur();
      }}
    />
  );
}

function InstructionsRow({ bot }: { bot: Bot }) {
  useInterfaceLanguage();
  const [editing, setEditing] = useState(false);
  const text = bot.instructions.trim();
  const words = text ? text.split(/\s+/u).length : 0;
  const lines = text ? text.split(/\n+/u).length : 0;
  const count = (n: number, unit: string) => `${n} ${unit}${n === 1 ? '' : 's'}`;
  const summary = !words
    ? uiText('common.none')
    : lines > 1
      ? `${count(lines, 'line')} · ${count(words, 'word')}`
      : count(words, 'word');
  return (
    <>
      <button
        type="button"
        className="panel-row-head"
        aria-label={uiText('common.edit_instructions')}
        onClick={() => setEditing(true)}
      >
        <span>{uiText('common.instructions')}</span>
        <span className="panel-row-value">{summary}</span>
        <ChevronRight size={14} aria-hidden="true" className="panel-row-icon" />
      </button>
      {editing && <InstructionsDialog bot={bot} onClose={() => setEditing(false)} />}
    </>
  );
}

function InstructionsDialog({ bot, onClose }: { bot: Bot; onClose(): void }) {
  useInterfaceLanguage();
  const [value, setValue] = useState(bot.instructions);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const changed = value.trim() !== bot.instructions.trim();
  async function save() {
    if (!changed) return onClose();
    setBusy(true);
    setError('');
    try {
      await changeBot(bot.id, { instructions: value.trim() });
      onClose();
    } catch (cause) {
      setError(errorMessage(cause));
      setBusy(false);
    }
  }
  return (
    <Dialog open onOpenChange={(next) => !next && !busy && onClose()}>
      <DialogContent className="instructions-dialog">
        <DialogTitle>{uiText('common.instructions')}</DialogTitle>
        <DialogDescription>
          {uiText('bots.tell_what_to_always_or', { name: bot.name })}
        </DialogDescription>
        <form
          onSubmit={(event) => {
            event.preventDefault();
            void save();
          }}
        >
          <textarea
            className="input"
            value={value}
            rows={10}
            autoFocus
            aria-label={uiText('common.instructions')}
            placeholder={uiText('bots.keep_answers_short_always_reply')}
            maxLength={botInstructionsLimit}
            disabled={busy}
            onChange={(event) => {
              setValue(event.target.value);
              setError('');
            }}
            onKeyDown={(event) => {
              if (event.key !== 'Enter' || !(event.metaKey || event.ctrlKey)) return;
              event.preventDefault();
              void save();
            }}
          />
          {error && <Notice kind="error">{error}</Notice>}
          <div className="instructions-dialog-actions">
            <Button type="button" variant="ghost" disabled={busy} onClick={onClose}>
              {uiText('common.cancel')}
            </Button>
            <Button type="submit" disabled={busy || !changed}>
              {busy ? 'Saving...' : uiText('common.save_2')}
            </Button>
          </div>
        </form>
      </DialogContent>
    </Dialog>
  );
}

interface BotChoices {
  apps: { slug: string; name: string }[];
  skills: { name: string; description: string }[];
}

function AdvancedRow({ bot }: { bot: Bot }) {
  useInterfaceLanguage();
  const [editing, setEditing] = useState(false);
  const mode = botMemoryModes.find((item) => item.id === (bot.memoryMode ?? 'own_and_shared'));
  return (
    <>
      <button
        type="button"
        className="panel-row-head"
        aria-label={uiText('bots.edit_memory_apps_and_skills')}
        onClick={() => setEditing(true)}
      >
        <span>{uiText('bots.memory_apps_and_skills')}</span>
        <span className="panel-row-value">{mode && uiText(`bots.memory_${mode.id}`)}</span>
        <ChevronRight size={14} aria-hidden="true" className="panel-row-icon" />
      </button>
      {editing && <AdvancedDialog bot={bot} onClose={() => setEditing(false)} />}
    </>
  );
}

function toggled(list: string[], key: string) {
  return list.includes(key) ? list.filter((item) => item !== key) : [...list, key];
}

function AdvancedDialog({ bot, onClose }: { bot: Bot; onClose(): void }) {
  useInterfaceLanguage();
  const [memoryMode, setMemoryMode] = useState<BotMemoryMode>(bot.memoryMode ?? 'own_and_shared');
  const [apps, setApps] = useState(bot.apps ?? []);
  const [skills, setSkills] = useState(bot.skills ?? []);
  const [choices, setChoices] = useState<BotChoices | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  useEffect(() => {
    api<BotChoices>('/api/bots/choices')
      .then(setChoices)
      .catch((cause) => setError(errorMessage(cause)));
  }, []);
  async function save() {
    setBusy(true);
    setError('');
    try {
      await changeBot(bot.id, { memoryMode, apps, skills, revision: bot.revision });
      onClose();
    } catch (cause) {
      setError(errorMessage(cause));
      setBusy(false);
    }
  }
  return (
    <Dialog open onOpenChange={(next) => !next && !busy && onClose()}>
      <DialogContent className="instructions-dialog">
        <DialogTitle>{uiText('bots.memory_apps_and_skills')}</DialogTitle>
        <DialogDescription>
          {uiText('bots.choose_what_can_remember_and', { name: bot.name })}
        </DialogDescription>
        <form
          onSubmit={(event) => {
            event.preventDefault();
            void save();
          }}
        >
          <fieldset disabled={busy}>
            <legend>{uiText('common.memory')}</legend>
            {botMemoryModes.map((item) => (
              <label key={item.id} className="panel-check">
                <input
                  type="radio"
                  name="bot-memory-mode"
                  checked={memoryMode === item.id}
                  onChange={() => setMemoryMode(item.id)}
                />
                <span>{uiText(`bots.memory_${item.id}`)}</span>
                <span className="panel-row-value">{uiText(`bots.memory_${item.id}_hint`)}</span>
              </label>
            ))}
          </fieldset>
          <fieldset disabled={busy || !choices}>
            <legend>{uiText('common.apps')}</legend>
            {choices?.apps.map((app) => (
              <label key={app.slug} className="panel-check">
                <input
                  type="checkbox"
                  checked={apps.includes(app.slug)}
                  onChange={() => setApps(toggled(apps, app.slug))}
                />
                <span>{app.name || app.slug}</span>
              </label>
            ))}
          </fieldset>
          <fieldset disabled={busy || !choices}>
            <legend>{uiText('common.skills')}</legend>
            {choices?.skills.map((skill) => (
              <label key={skill.name} className="panel-check">
                <input
                  type="checkbox"
                  checked={skills.includes(skill.name)}
                  onChange={() => setSkills(toggled(skills, skill.name))}
                />
                <span>{skill.description}</span>
              </label>
            ))}
          </fieldset>
          {error && <Notice kind="error">{error}</Notice>}
          <div className="instructions-dialog-actions">
            <Button type="button" variant="ghost" disabled={busy} onClick={onClose}>
              {uiText('common.cancel')}
            </Button>
            <Button type="submit" disabled={busy}>
              {busy ? 'Saving...' : uiText('common.save_2')}
            </Button>
          </div>
        </form>
      </DialogContent>
    </Dialog>
  );
}

function RemoveBotLink({ bot }: { bot: Bot }) {
  useInterfaceLanguage();
  const [open, setOpen] = useState(false);
  return (
    <>
      <button type="button" className="panel-remove" onClick={() => setOpen(true)}>
        {uiText('common.remove', { name: bot.name })}
      </button>
      {open && <RemoveBotDialog bot={bot} onClose={() => setOpen(false)} />}
    </>
  );
}

export function BotPanelContent({
  bot,
  tasks,
  onOpen,
  onAsk,
  close,
}: {
  close: ReactNode;
  bot?: Bot;
  tasks: Task[];
  onOpen(view: WorkView): void;
  onAsk(text: string): void;
}) {
  useInterfaceLanguage();
  const [tab, setTab] = useState<'work' | 'settings'>('work');
  return (
    <>
      <div className="panel-head">
        <div className="panel-head-top">{close}</div>
        <div className="panel-identity">
          {bot ? (
            <AvatarField
              key={bot.id}
              name={bot.name}
              avatar={bot.avatar}
              status={bot.status}
              bot={bot}
              size="hero"
              onPick={(avatar) => changeBot(bot.id, { avatar })}
            />
          ) : (
            <NodAvatar size="hero" pokeable paused />
          )}
          <div className="panel-identity-text">
            {bot ? (
              <NameField key={bot.id} bot={bot} />
            ) : (
              <>
                <h2>Nod</h2>
                <p>{uiText('shell.your_main_assistant')}</p>
              </>
            )}
          </div>
        </div>
      </div>
      <Tabs
        id="panel-tabs"
        panelId="panel-body"
        label={bot ? uiText('common.panel', { name: bot.name }) : uiText('common.nod_panel')}
        className="panel-tabs"
        items={[
          { value: 'work', label: uiText('common.tasks_2') },
          { value: 'settings', label: uiText('common.settings') },
        ]}
        value={tab}
        onValueChange={setTab}
      />
      <div
        className="panel-body"
        id="panel-body"
        role="tabpanel"
        aria-labelledby={`panel-tabs-${tab}`}
      >
        {tab === 'work' ? (
          <PanelWork
            botId={bot?.id}
            name={bot?.name ?? 'Nod'}
            tasks={tasks}
            onOpen={onOpen}
            onAsk={onAsk}
          />
        ) : bot ? (
          <>
            <div className="panel-rows">
              <div className="panel-row">
                <div className="panel-row-head panel-row-still">
                  <span>{uiText('common.model')}</span>
                  <Suspense fallback={null}>
                    <BotModel bot={bot} />
                  </Suspense>
                </div>
              </div>
              <div className="panel-row">
                <InstructionsRow key={bot.id} bot={bot} />
              </div>
              <div className="panel-row">
                <AdvancedRow key={bot.id} bot={bot} />
              </div>
            </div>
            <RemoveBotLink key={bot.id} bot={bot} />
          </>
        ) : (
          <>
            <div className="panel-rows">
              <div className="panel-row">
                <div className="panel-row-head panel-row-still">
                  <span>{uiText('common.model')}</span>
                  <span className="panel-row-value">
                    <NodModelName />
                  </span>
                </div>
              </div>
              <div className="panel-row">
                <div className="panel-row-head panel-row-still">
                  <span>{uiText('common.apps')}</span>
                  <span className="panel-row-value">{uiText('bots.all_connected_apps')}</span>
                </div>
              </div>
              <div className="panel-row">
                <div className="panel-row-head panel-row-still">
                  <span>{uiText('common.memory')}</span>
                  <span className="panel-row-value">{uiText('common.yours')}</span>
                </div>
              </div>
            </div>
          </>
        )}
      </div>
    </>
  );
}
