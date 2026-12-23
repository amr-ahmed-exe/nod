import { focusMessage } from '../lib/bots';
import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type ChangeEvent,
  type FormEvent,
  type ReactNode,
} from 'react';
import {
  Check,
  ChevronLeft,
  ChevronRight,
  Copy,
  FileArchive,
  Import,
  Merge,
  MessageCircle,
  PenLine,
  Plus,
  RefreshCw,
  Trash2,
  Undo2,
  X,
} from '../components/icons';
import {
  memoryAreas,
  noteChars,
  skillChars,
  skillDescriptionChars,
  type ArchivedLearnedSkill,
  type AddedSkill,
  type AddedSkillPreview,
  type BuiltInSkill,
  type LearnedSkill,
  type LocalSkill,
  type MemoryArchived,
  type MemoryArea,
  type MemoryImported,
  type MemoryNote,
  type MemorySource,
  type MemoryStatus,
  type MemoryUpdate,
  type MemoryView,
  skillTitle,
} from '../../shared/memory';
import { memoryImportPrompt, parseMemoryImport, type ImportedNote } from '../lib/memory-import';
import { Switch } from '../components/check-controls';
import {
  Button,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogTitle,
  Field,
  Loading,
  Notice,
  SearchField,
  Toggle,
  ToggleGroup,
} from '../components/ui';
import Select from '../components/select';
import { SettingRow } from '../components/setting-row';
import { useHistoryEntry } from '../hooks/use-history-entry';
import { usePageData } from '../hooks/use-page-data';
import { useMemoryDocument } from '../components/memory-documents';
import { api, ApiError, errorMessage } from '../lib/api';
import { downloadExport } from '../lib/download';
import { Tooltip } from '../components/tooltip';
import { AddedSkillReview, SkillBody, SkillHeader } from '../components/added-skill-review';
import { useSettingsDraft } from '../components/settings-drafts';
import {
  dayKey,
  formatCalendarDate,
  formatDayLabel,
  formatNumber,
  useDateFormat,
} from '../lib/date-format';
import { clsx as cn } from 'clsx';
import { confirmNavigation, isPrimaryModifier } from '../lib/navigation';
import './memory.css';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

type Stage = MemoryStatus | 'archive' | 'skills';
type Selection =
  | { note: string }
  | { archived: string }
  | { skill: string }
  | { addedSkill: string }
  | { builtIn: string }
  | { archivedSkill: string }
  | null;

export type MemoryNavigationState = {
  stage: Stage | null;
  query: string;
  selection: Selection;
};

type Section = 'notes' | 'skills';

const stageLabel: Record<MemoryStatus, string> = {
  get tentative() {
    return uiText('common.not_sure');
  },
  get observed() {
    return uiText('common.learned');
  },
  get stated() {
    return uiText('common.confirmed');
  },
};
const skillStages: Array<{ id: Stage; label: string; hint: string }> = [
  {
    id: 'skills',
    get label() {
      return uiText('common.active_2');
    },
    get hint() {
      return uiText('memory.how_to_do_a_task');
    },
  },
  {
    id: 'archive',
    get label() {
      return uiText('common.disabled');
    },
    get hint() {
      return uiText('memory.skills_nod_wrote_that_moved');
    },
  },
];
const reasons: Record<MemoryArchived['reason'], string> = {
  get superseded() {
    return uiText('common.replaced');
  },
  get merged() {
    return uiText('common.merged');
  },
  get duplicate() {
    return uiText('common.duplicate');
  },
  get expired() {
    return uiText('common.expired_2');
  },
  get stale() {
    return uiText('memory.not_mentioned_again');
  },
  get obsolete() {
    return uiText('memory.no_longer_true');
  },
  get contradicted() {
    return uiText('common.contradicted');
  },
  get manual() {
    return uiText('memory.archived_by_you');
  },
};
const channels: Record<string, string> = {
  get web() {
    return uiText('common.nod_web');
  },
  telegram: 'Telegram',
  whatsapp: 'WhatsApp',
};

const archivedKey = (item: MemoryArchived) => `${item.path}@${item.archived}`;
const archivedSkillKey = (item: ArchivedLearnedSkill) => `${item.name}@${item.archived}`;
const noteCount = (count: number) =>
  count === 1 ? uiText('common.1_note') : uiText('common.notes', { count: formatNumber(count) });

function MemoryMark({ stage }: { stage: Stage }) {
  return (
    <svg className={cn('memory-mark', stage)} viewBox="0 0 16 16" aria-hidden="true">
      <circle className="memory-mark-ring" cx="8" cy="8" r="5.5" />
      {stage === 'observed' && <path className="memory-mark-fill" d="M8 2.5a5.5 5.5 0 0 0 0 11z" />}
      {stage === 'archive' && <path className="memory-mark-cross" d="M4.1 11.9l7.8-7.8" />}
      {stage === 'skills' && <path className="memory-mark-cross" d="M5.5 6.5h5M5.5 9.5h5" />}
    </svg>
  );
}

function Stages({
  counts,
  selected,
  onSelect,
  disabled,
}: {
  counts: Record<Stage, number>;
  selected: Stage | null;
  onSelect(stage: Stage | null): void;
  disabled?: boolean;
}) {
  useInterfaceLanguage();
  return (
    <ToggleGroup
      className="memory-stages"
      aria-label={uiText('memory.filter_by_status')}
      value={[selected ?? 'skills']}
      disabled={disabled}
      onValueChange={([value]) => onSelect(value ?? null)}
    >
      {skillStages.map((stage) => (
        <Tooltip key={stage.id} content={stage.hint}>
          <Toggle value={stage.id} className="memory-stage">
            <MemoryMark stage={stage.id} />
            {stage.label}
            <span className="memory-stage-count">{counts[stage.id]}</span>
          </Toggle>
        </Tooltip>
      ))}
    </ToggleGroup>
  );
}

function Sources({
  sources,
  onOpenSource,
}: {
  sources: MemorySource[];
  onOpenSource(messageId: string, botId?: string): void;
}) {
  useInterfaceLanguage();
  const format = useDateFormat();
  return sources
    .toSorted((a, b) => (b.at ?? '').localeCompare(a.at ?? ''))
    .map((source) => (
      <figure key={source.id} className="memory-source">
        {source.canOpenInCurrentChat ? (
          <Button
            variant="ghost"
            size="sm"
            className="memory-source-link"
            onClick={() => onOpenSource(source.id, source.botId)}
          >
            <MessageCircle size={14} aria-hidden="true" />
            {uiText('common.view_message')}
          </Button>
        ) : (
          <blockquote>
            {source.quote || source.text || uiText('memory.this_message_is_no_longer')}
          </blockquote>
        )}
        {source.at && (
          <figcaption>
            {source.chat ? `${source.chat} · ` : ''}
            {channels[source.channel ?? 'web'] ?? source.channel} ·{' '}
            {formatDayLabel(source.at, format)}
          </figcaption>
        )}
      </figure>
    ));
}

function Fact({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div>
      <dt>{label}</dt>
      <dd>{children}</dd>
    </div>
  );
}

function MemoryDetails({
  children,
  dateLabel = uiText('common.last_updated'),
  updated,
  sources = [],
  history = [],
  origin,
  task,
  onOpenSource,
}: {
  children?: ReactNode;
  dateLabel?: string;
  updated: string;
  sources?: MemorySource[];
  history?: MemoryArchived[];
  origin?: string;
  task?: string | null;
  onOpenSource(messageId: string, botId?: string): void;
}) {
  useInterfaceLanguage();
  const format = useDateFormat();
  return (
    <dl className="memory-facts">
      {children}
      <Fact label={dateLabel}>
        <time dateTime={updated}>{formatDayLabel(updated, format)}</time>
      </Fact>
      <Fact label={task !== undefined ? uiText('common.original_task') : uiText('common.source')}>
        {task !== undefined ? (
          task || uiText('common.source_unavailable')
        ) : sources.length ? (
          <Sources sources={sources} onOpenSource={onOpenSource} />
        ) : (
          origin || uiText('common.source_unavailable')
        )}
      </Fact>
      {history.length > 0 && (
        <Fact label={uiText('common.earlier_versions')}>
          <div className="memory-history">
            {history.map((item) => (
              <p key={archivedKey(item)}>
                {reasons[item.reason]} “{item.text}” · {formatDayLabel(item.archived, format)}
              </p>
            ))}
          </div>
        </Fact>
      )}
    </dl>
  );
}

const BackLabel = createContext('');

function Back({ onBack, disabled }: { onBack?: () => void; disabled?: boolean }) {
  const label = useContext(BackLabel) || uiText('section.memory');
  return onBack ? (
    <Button variant="ghost" size="sm" className="memory-back" disabled={disabled} onClick={onBack}>
      <ChevronLeft size={16} aria-hidden="true" />
      {label}
    </Button>
  ) : null;
}

function scrollParent(element: HTMLElement | null) {
  for (let node = element?.parentElement; node; node = node.parentElement) {
    if (/auto|scroll/.test(getComputedStyle(node).overflowY)) return node;
  }
  return null;
}

function NoteDetail({
  note,
  history,
  onChange,
  onArchive,
  onForget,
  onShare,
  onBack,
  onDirtyChange,
  onOpenSource,
  startEditing,
}: {
  note: MemoryNote;
  history: MemoryArchived[];
  onChange(body: { text?: string; expires?: string | null; confirm?: true }): Promise<void>;
  onArchive(): Promise<void>;
  onForget(): Promise<void>;
  onShare?: () => Promise<void>;
  onBack?: () => void;
  onDirtyChange?(dirty: boolean): void;
  onOpenSource(messageId: string, botId?: string): void;
  startEditing?: boolean;
}) {
  useInterfaceLanguage();
  const format = useDateFormat();
  const [mode, setMode] = useState<'view' | 'edit' | 'forget'>(startEditing ? 'edit' : 'view');
  const [text, setText] = useState(note.text);
  const [expires, setExpires] = useState(note.expires ?? '');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const busyRef = useRef(false);
  const form = useRef<HTMLFormElement>(null);
  const latest = useRef({ text, expires, note });
  latest.current = { text, expires, note };
  const changes =
    mode === 'edit'
      ? [
          ...(text.trim() !== note.text
            ? [{ label: uiText('common.note_text'), before: note.text, after: text.trim() }]
            : []),
          ...((expires || null) !== note.expires
            ? [
                {
                  label: uiText('memory.note_end_date'),
                  before: note.expires || uiText('memory.no_end_date'),
                  after: expires || uiText('memory.no_end_date'),
                },
              ]
            : []),
        ]
      : [];
  const dirty = changes.length > 0;
  useEffect(() => {
    onDirtyChange?.(dirty || busy);
    return () => onDirtyChange?.(false);
  }, [dirty, busy, onDirtyChange]);
  useEffect(() => {
    if (mode === 'edit') form.current?.querySelector('textarea')?.focus();
  }, [mode]);
  function discard() {
    if (busyRef.current) return;
    setText(latest.current.note.text);
    setExpires(latest.current.note.expires ?? '');
    setError('');
    setMode('view');
  }
  function edit() {
    setText(note.text);
    setExpires(note.expires ?? '');
    setError('');
    setMode('edit');
  }
  async function run(action: () => Promise<void>) {
    if (busyRef.current) return false;
    busyRef.current = true;
    setBusy(true);
    setError('');
    try {
      await action();
      return true;
    } catch (cause) {
      setError(errorMessage(cause));
      return false;
    } finally {
      busyRef.current = false;
      setBusy(false);
    }
  }
  async function saveDraft() {
    if (busyRef.current) return false;
    if (!dirty) {
      discard();
      return true;
    }
    if (!text.trim()) {
      setError(uiText('memory.write_a_note_before_saving'));
      form.current?.querySelector('textarea')?.focus();
      return false;
    }
    if (!form.current?.reportValidity()) return false;
    const submitted = { text: text.trim(), expires: expires || null };
    const body = {
      ...(submitted.text !== note.text ? { text: submitted.text } : {}),
      ...(submitted.expires !== note.expires ? { expires: submitted.expires } : {}),
    };
    const saved = await run(() => onChange(body));
    if (
      saved &&
      latest.current.text.trim() === submitted.text &&
      (latest.current.expires || null) === submitted.expires
    )
      setMode('view');
    return saved;
  }
  useSettingsDraft(`memory-note:${note.path}`, { changes, busy, save: saveDraft, discard });
  return (
    <article className="memory-detail">
      <Back onBack={onBack} disabled={dirty || busy} />
      <div className="memory-detail-header">
        <h3 className="memory-item-title" tabIndex={-1}>
          {uiText(`memory.area_${note.area}`)}
        </h3>
        {mode === 'view' && (
          <div className="memory-actions">
            <Button variant="secondary" size="sm" disabled={busy} onClick={edit}>
              {uiText('common.edit_5')}
            </Button>
            {onShare && (
              <Button variant="ghost" size="sm" disabled={busy} onClick={() => void run(onShare)}>
                <Merge size={16} aria-hidden="true" />
                {uiText('memory.move_to_shared')}
              </Button>
            )}
            <Button variant="ghost" size="sm" disabled={busy} onClick={() => void run(onArchive)}>
              {uiText('common.archive')}
            </Button>
            <Button
              variant="ghost"
              size="sm"
              className="memory-forget"
              disabled={busy}
              onClick={() => setMode('forget')}
            >
              {uiText('common.forget')}
            </Button>
          </div>
        )}
      </div>
      {error && <Notice>{error}</Notice>}
      {mode === 'forget' && (
        <div className="memory-confirm">
          <p>{uiText('memory.forget_this_note_and_its')}</p>
          <div className="memory-actions">
            <Button
              variant="destructive"
              size="sm"
              disabled={busy}
              onClick={() => void run(onForget)}
            >
              {uiText('common.forget_note')}
            </Button>
            <Button variant="ghost" size="sm" disabled={busy} onClick={discard}>
              {uiText('common.keep_note')}
            </Button>
          </div>
        </div>
      )}
      {mode === 'edit' ? (
        <form
          ref={form}
          className="memory-form"
          onSubmit={(event) => {
            event.preventDefault();
            void saveDraft();
          }}
          onKeyDown={(event) => {
            if (event.defaultPrevented || event.nativeEvent.isComposing || event.keyCode === 229)
              return;
            if (event.key === 'Escape' && !busy) {
              event.preventDefault();
              event.stopPropagation();
              if (!dirty) discard();
            }
            if (
              event.key === 'Enter' &&
              isPrimaryModifier(event) &&
              !event.altKey &&
              !event.shiftKey &&
              !event.repeat
            ) {
              event.preventDefault();
              if (!busy) event.currentTarget.requestSubmit();
            }
          }}
        >
          <Field label={uiText('common.note')}>
            <textarea
              className="input"
              value={text}
              maxLength={noteChars}
              rows={4}
              required
              onChange={(event) => setText(event.target.value)}
            />
          </Field>
          <Field
            label={uiText('common.keep_until')}
            hint={uiText('memory.optional_after_this_date_the')}
          >
            <input
              className="input memory-short-input"
              type="date"
              value={expires}
              min={expires === (note.expires ?? '') ? undefined : dayKey(Date.now(), format)}
              onChange={(event) => setExpires(event.target.value)}
            />
          </Field>
          <div className="memory-actions">
            <Button type="submit" size="sm" disabled={busy || !text.trim() || !dirty}>
              {uiText('common.save_2')}
            </Button>
            <Button type="button" variant="ghost" size="sm" disabled={busy} onClick={discard}>
              {uiText('common.cancel')}
            </Button>
          </div>
        </form>
      ) : (
        <MemoryDetails
          updated={note.updated}
          sources={note.sources}
          history={history}
          origin={
            note.learnedFrom === 'email'
              ? uiText('memory.learned_from_your_sent_email')
              : note.edited
                ? uiText('memory.written_by_you')
                : undefined
          }
          onOpenSource={onOpenSource}
        >
          <Fact label={uiText('common.note')}>
            <p className="memory-text">{note.text}</p>
          </Fact>
          <Fact label={uiText('common.status')}>
            <div className="memory-fact-status">
              {stageLabel[note.status]}
              {note.status !== 'stated' && (
                <Button
                  variant="outline"
                  size="sm"
                  disabled={busy || mode !== 'view'}
                  onClick={() => void run(() => onChange({ confirm: true }))}
                >
                  {uiText('common.confirm')}
                </Button>
              )}
            </div>
          </Fact>
          {note.expires && (
            <Fact label={uiText('common.keep_until')}>
              {formatCalendarDate(note.expires, format)}
            </Fact>
          )}
        </MemoryDetails>
      )}
    </article>
  );
}

function ArchivedDetail({
  item,
  onRestore,
  onForget,
  onBack,
  onOpenSource,
}: {
  item: MemoryArchived | ArchivedLearnedSkill;
  onRestore(newName?: string): Promise<void>;
  onForget(): Promise<void>;
  onBack?: () => void;
  onOpenSource(messageId: string, botId?: string): void;
}) {
  useInterfaceLanguage();
  const noun = uiText('name' in item ? 'memory.the_skill' : 'memory.the_note');
  const [busy, setBusy] = useState(false);
  const [forgetting, setForgetting] = useState(false);
  const [error, setError] = useState('');
  const [newName, setNewName] = useState('');
  const busyRef = useRef(false);
  const clash = 'name' in item && item.builtInName === true;
  async function run(action: () => Promise<void>) {
    if (busyRef.current) return;
    busyRef.current = true;
    setBusy(true);
    setError('');
    try {
      await action();
    } catch (cause) {
      setError(errorMessage(cause));
    } finally {
      busyRef.current = false;
      setBusy(false);
    }
  }
  return (
    <article className="memory-detail">
      <Back onBack={onBack} disabled={busy} />
      <div className="memory-detail-header">
        <h3 className="memory-item-title" tabIndex={-1}>
          {'name' in item ? skillTitle(item.name) : uiText(`memory.area_${item.area}`)}
        </h3>
        {!forgetting && (
          <div className="memory-actions">
            <Button
              variant="secondary"
              size="sm"
              disabled={busy}
              onClick={() => void run(() => onRestore())}
            >
              {uiText('common.bring_back')}
            </Button>
            <Button
              variant="ghost"
              size="sm"
              className="memory-forget"
              disabled={busy}
              onClick={() => setForgetting(true)}
            >
              {uiText('common.forget')}
            </Button>
          </div>
        )}
      </div>
      {error && <Notice>{error}</Notice>}
      {clash && !forgetting && (
        <form
          className="memory-actions"
          onSubmit={(event) => {
            event.preventDefault();
            if (newName.trim()) void run(() => onRestore(newName.trim()));
          }}
        >
          <p className="memory-meta">{uiText('memory.a_built_in_skill_has')}</p>
          <Field label={uiText('common.new_name')}>
            <input
              className="input"
              value={newName}
              maxLength={60}
              onChange={(event) => setNewName(event.target.value)}
            />
          </Field>
          <Button type="submit" size="sm" disabled={busy || !newName.trim()}>
            {uiText('memory.bring_back_under_this_name')}
          </Button>
        </form>
      )}
      {forgetting && (
        <div className="memory-confirm">
          <p>{uiText('memory.forget_this_archived', { noun })}</p>
          <div className="memory-actions">
            <Button
              variant="destructive"
              size="sm"
              disabled={busy}
              onClick={() => void run(onForget)}
            >
              {uiText('common.forget_2', { noun })}
            </Button>
            <Button variant="ghost" size="sm" disabled={busy} onClick={() => setForgetting(false)}>
              {uiText('common.keep', { noun })}
            </Button>
          </div>
        </div>
      )}
      {'name' in item ? (
        <>
          <p className="memory-meta">
            {uiText('memory.moved_here_when_nod_had', { description: item.description })}
          </p>
          <SkillBody text={item.body} />
        </>
      ) : (
        <MemoryDetails
          dateLabel={uiText('common.archived')}
          updated={item.archived}
          sources={item.sources}
          onOpenSource={onOpenSource}
        >
          <Fact label={uiText('common.note')}>
            <p className="memory-text">{item.text}</p>
          </Fact>
          <Fact label={uiText('common.reason')}>{reasons[item.reason]}</Fact>
        </MemoryDetails>
      )}
    </article>
  );
}

function SkillDetail({
  skill,
  onChange,
  onRestore,
  onForget,
  onBack,
  onDirtyChange,
  onOpenSource,
}: {
  skill: LearnedSkill;
  onChange(body: { description: string; body: string }): Promise<void>;
  onRestore(version: number): Promise<void>;
  onForget(): Promise<void>;
  onBack?: () => void;
  onDirtyChange?(dirty: boolean): void;
  onOpenSource(messageId: string, botId?: string): void;
}) {
  useInterfaceLanguage();
  const [mode, setMode] = useState<'view' | 'edit' | 'forget'>('view');
  const [description, setDescription] = useState(skill.description);
  const [body, setBody] = useState(skill.body);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const busyRef = useRef(false);
  const latest = useRef({ description, body, skill });
  latest.current = { description, body, skill };
  const changes =
    mode === 'edit'
      ? [
          ...(description.trim() !== skill.description
            ? [
                {
                  label: uiText('common.skill_description'),
                  before: skill.description,
                  after: description.trim(),
                },
              ]
            : []),
          ...(body.trim() !== skill.body
            ? [{ label: uiText('common.skill_steps'), before: skill.body, after: body.trim() }]
            : []),
        ]
      : [];
  const dirty = changes.length > 0;
  useEffect(() => {
    onDirtyChange?.(dirty || busy);
    return () => onDirtyChange?.(false);
  }, [dirty, busy, onDirtyChange]);
  function discard() {
    if (busyRef.current) return;
    setDescription(latest.current.skill.description);
    setBody(latest.current.skill.body);
    setError('');
    setMode('view');
  }
  async function run(action: () => Promise<void>) {
    if (busyRef.current) return false;
    busyRef.current = true;
    setBusy(true);
    setError('');
    try {
      await action();
      return true;
    } catch (cause) {
      setError(errorMessage(cause));
      return false;
    } finally {
      busyRef.current = false;
      setBusy(false);
    }
  }
  async function saveDraft() {
    if (busyRef.current) return false;
    if (!description.trim() || !body.trim()) {
      setError(uiText('memory.add_a_description_and_steps'));
      return false;
    }
    if (!dirty) {
      discard();
      return true;
    }
    const submitted = { description: description.trim(), body: body.trim() };
    const saved = await run(() => onChange(submitted));
    if (
      saved &&
      latest.current.description.trim() === submitted.description &&
      latest.current.body.trim() === submitted.body
    )
      setMode('view');
    return saved;
  }
  useSettingsDraft(`memory-skill:${skill.name}`, { changes, busy, save: saveDraft, discard });
  return (
    <article className="memory-detail">
      <Back onBack={onBack} disabled={dirty || busy} />
      <p className="memory-status">
        <MemoryMark stage="skills" />
        {skill.overlayFor
          ? uiText('memory.overlay_for', { overlayFor: skill.overlayFor })
          : uiText('common.skill')}
        {skill.version ? ` · v${skill.version}` : ''}
        {skill.stale ? uiText('memory.needs_review') : ''}
      </p>
      {mode === 'edit' ? (
        <form
          className="memory-form"
          onSubmit={(event) => {
            event.preventDefault();
            void saveDraft();
          }}
          onKeyDown={(event) => {
            if (event.defaultPrevented || event.nativeEvent.isComposing || event.keyCode === 229)
              return;
            if (event.key === 'Escape' && !busy) {
              event.preventDefault();
              event.stopPropagation();
              if (!dirty) discard();
            }
            if (
              event.key === 'Enter' &&
              isPrimaryModifier(event) &&
              !event.altKey &&
              !event.shiftKey &&
              !event.repeat
            ) {
              event.preventDefault();
              if (!busy) event.currentTarget.requestSubmit();
            }
          }}
        >
          <Field label={uiText('memory.when_to_use_it')}>
            <input
              className="input"
              value={description}
              maxLength={skillDescriptionChars}
              required
              autoFocus
              onChange={(event) => setDescription(event.target.value)}
            />
          </Field>
          <Field label={uiText('common.steps')}>
            <textarea
              className="input memory-skill-body"
              value={body}
              maxLength={skillChars}
              rows={12}
              required
              onChange={(event) => setBody(event.target.value)}
            />
          </Field>
          <div className="memory-actions">
            <Button
              type="submit"
              size="sm"
              disabled={busy || !description.trim() || !body.trim() || !dirty}
            >
              {uiText('common.save_2')}
            </Button>
            <Button type="button" variant="ghost" size="sm" disabled={busy} onClick={discard}>
              {uiText('common.cancel')}
            </Button>
          </div>
        </form>
      ) : (
        <>
          <SkillHeader name={skill.name} description={skill.description} />
          <SkillBody text={skill.body} />
        </>
      )}
      {error && <Notice>{error}</Notice>}
      {mode === 'forget' ? (
        <div className="memory-confirm">
          <p>{uiText('memory.forget_this_skill')}</p>
          <div className="memory-actions">
            <Button
              variant="destructive"
              size="sm"
              disabled={busy}
              onClick={() => void run(onForget)}
            >
              {uiText('common.forget_skill')}
            </Button>
            <Button variant="ghost" size="sm" disabled={busy} onClick={discard}>
              {uiText('common.keep_skill')}
            </Button>
          </div>
        </div>
      ) : (
        mode === 'view' && (
          <div className="memory-actions">
            <Button
              variant="outline"
              size="sm"
              disabled={busy}
              onClick={() => {
                setDescription(skill.description);
                setBody(skill.body);
                setMode('edit');
              }}
            >
              <PenLine size={15} aria-hidden="true" />
              {uiText('common.edit_skill')}
            </Button>
            <Button variant="ghost" size="sm" disabled={busy} onClick={() => setMode('forget')}>
              {uiText('common.forget_skill')}
            </Button>
            {skill.history && skill.history.length > 0 && (
              <Button
                variant="ghost"
                size="sm"
                disabled={busy}
                onClick={() => void run(() => onRestore(skill.history!.at(-1)!.version))}
              >
                <Undo2 size={15} aria-hidden="true" />
                {uiText('common.restore_v')}
                {skill.history.at(-1)!.version}
              </Button>
            )}
          </div>
        )
      )}
      {mode === 'view' && (
        <MemoryDetails updated={skill.updated} task={skill.task} onOpenSource={onOpenSource} />
      )}
    </article>
  );
}

function BuiltInSkillDetail({
  skill,
  onBack,
  onSwitch,
  onCopy,
}: {
  skill: BuiltInSkill;
  onBack?: () => void;
  onSwitch(enabled: boolean): Promise<void>;
  onCopy(): Promise<void>;
}) {
  useInterfaceLanguage();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  async function run(action: () => Promise<void>) {
    setBusy(true);
    setError('');
    try {
      await action();
    } catch (cause) {
      setError(errorMessage(cause));
    } finally {
      setBusy(false);
    }
  }
  return (
    <article className="memory-detail">
      <Back onBack={onBack} disabled={busy} />
      <p className="memory-status">
        <MemoryMark stage="skills" />
        {skill.enabled
          ? uiText('common.built_in_skill')
          : uiText('memory.built_in_skill_turned_off')}
      </p>
      <SkillHeader
        name={skill.name}
        description={skill.description}
        source={uiText('memory.built_in_with_nod')}
      />
      <SkillBody text={skill.body} />
      {error && <Notice>{error}</Notice>}
      <div className="memory-actions">
        <Button
          variant={skill.enabled ? 'ghost' : undefined}
          size="sm"
          disabled={busy}
          onClick={() => void run(() => onSwitch(!skill.enabled))}
        >
          {skill.enabled ? uiText('common.turn_off') : uiText('common.turn_on_2')}
        </Button>
        <Button variant="ghost" size="sm" disabled={busy} onClick={() => void run(onCopy)}>
          <Copy size={15} aria-hidden="true" />
          {uiText('memory.copy_to_edit')}
        </Button>
      </div>
    </article>
  );
}

function AddedSkillDetail({
  skill,
  onBack,
  onConfirm,
  onForget,
  onUpdate,
}: {
  skill: AddedSkill;
  onBack?: () => void;
  onConfirm(): Promise<void>;
  onForget(): Promise<void>;
  onUpdate(hash: string): Promise<void>;
}) {
  useInterfaceLanguage();
  const [busy, setBusy] = useState(false);
  const [forgetting, setForgetting] = useState(false);
  const [error, setError] = useState('');
  const [update, setUpdate] = useState<AddedSkillPreview | null>(null);
  const checkable = /^(https:|~\/)/.test(skill.source);
  const check = () =>
    api<AddedSkillPreview>('/api/memory/added-skills/preview', {
      method: 'POST',
      body: JSON.stringify({ name: skill.name }),
    });
  async function run(action: () => Promise<void>) {
    setBusy(true);
    setError('');
    try {
      await action();
    } catch (cause) {
      setError(errorMessage(cause));
    } finally {
      setBusy(false);
    }
  }
  return (
    <article className="memory-detail">
      <Back onBack={onBack} disabled={busy} />
      <p className="memory-status">
        <MemoryMark stage="skills" />
        {uiText('common.added_skill')}
      </p>
      {!update && (
        <>
          <SkillHeader name={skill.name} description={skill.description} source={skill.source} />
        </>
      )}
      {!skill.inUse && <Notice>{uiText('memory.this_skill_changed_outside_nod')}</Notice>}
      {update ? (
        <div className="memory-form">
          <AddedSkillReview preview={update} />
        </div>
      ) : (
        <SkillBody text={skill.body} />
      )}
      {error && <Notice>{error}</Notice>}
      {update ? (
        <div className="memory-actions">
          <Button
            size="sm"
            disabled={busy}
            onClick={() =>
              void run(async () => {
                try {
                  await onUpdate(update.hash);
                  setUpdate(null);
                } catch (cause) {
                  if (!(cause instanceof ApiError) || cause.status !== 409) throw cause;
                  setUpdate(await check());
                  throw new Error(uiText('memory.the_skill_changed_since_you'));
                }
              })
            }
          >
            {uiText('common.update_skill')}
          </Button>
          <Button
            variant="ghost"
            size="sm"
            disabled={busy}
            onClick={() => {
              setUpdate(null);
              setError('');
            }}
          >
            {uiText('common.cancel')}
          </Button>
        </div>
      ) : forgetting ? (
        <div className="memory-confirm">
          <p>{uiText('memory.forget_this_skill')}</p>
          <div className="memory-actions">
            <Button
              variant="destructive"
              size="sm"
              disabled={busy}
              onClick={() => void run(onForget)}
            >
              {uiText('common.forget_skill')}
            </Button>
            <Button variant="ghost" size="sm" disabled={busy} onClick={() => setForgetting(false)}>
              {uiText('common.keep_skill')}
            </Button>
          </div>
        </div>
      ) : (
        <div className="memory-actions">
          {!skill.inUse && (
            <Button size="sm" disabled={busy} onClick={() => void run(onConfirm)}>
              <Check size={15} aria-hidden="true" />
              {uiText('memory.use_this_skill')}
            </Button>
          )}
          {checkable && (
            <Button
              variant="ghost"
              size="sm"
              disabled={busy}
              onClick={() => void run(async () => setUpdate(await check()))}
            >
              <RefreshCw size={15} aria-hidden="true" />
              {uiText('memory.check_for_update')}
            </Button>
          )}
          <Button variant="ghost" size="sm" disabled={busy} onClick={() => setForgetting(true)}>
            <Trash2 size={15} aria-hidden="true" />
            {uiText('common.forget_skill')}
          </Button>
        </div>
      )}
    </article>
  );
}

function ImportSkill({
  onClose,
  onAdd,
}: {
  onClose(): void;
  onAdd(body: ({ text: string } | { path: string }) & { hash: string }): Promise<void>;
}) {
  useInterfaceLanguage();
  const [text, setText] = useState('');
  const [found, setFound] = useState<LocalSkill[]>([]);
  const [input, setInput] = useState<{ text: string } | { path: string }>({ text: '' });
  const [preview, setPreview] = useState<AddedSkillPreview | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [query, setQuery] = useState('');
  const scrolled = useRef(0);
  const usable = found.filter((skill) => !skill.problem);
  const broken = found.filter((skill) => skill.problem);
  const words = query.trim().toLowerCase();
  const shown = words
    ? usable.filter((skill) =>
        `${skill.name ?? ''} ${skill.name ? skillTitle(skill.name) : ''} ${skill.path}`
          .toLowerCase()
          .includes(words),
      )
    : usable;
  useEffect(() => {
    api<LocalSkill[]>('/api/memory/added-skills/local')
      .then(setFound)
      .catch(() => setFound([]));
  }, []);
  async function run(action: () => Promise<void>) {
    setBusy(true);
    setError('');
    try {
      await action();
    } catch (cause) {
      setError(errorMessage(cause));
    } finally {
      setBusy(false);
    }
  }
  function review(next: { text: string } | { path: string }) {
    void run(async () => {
      const result = await api<AddedSkillPreview>('/api/memory/added-skills/preview', {
        method: 'POST',
        body: JSON.stringify(next),
      });
      setInput(next);
      setPreview(result);
    });
  }
  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent className="memory-dialog" aria-describedby={undefined} data-analytics-private>
        <DialogTitle>
          {preview?.replaces
            ? uiText('common.review_update')
            : preview
              ? uiText('common.review_skill')
              : uiText('memory.add_a_skill')}
        </DialogTitle>
        {preview ? (
          <div className="memory-form">
            <AddedSkillReview preview={preview} />
            {error && <Notice>{error}</Notice>}
            <div className="memory-actions">
              <Button
                disabled={busy}
                onClick={() =>
                  void run(async () => {
                    try {
                      await onAdd({ ...input, hash: preview.hash });
                    } catch (cause) {
                      if (!(cause instanceof ApiError) || cause.status !== 409) throw cause;
                      setPreview(
                        await api<AddedSkillPreview>('/api/memory/added-skills/preview', {
                          method: 'POST',
                          body: JSON.stringify(input),
                        }),
                      );
                      throw new Error(uiText('memory.the_skill_changed_since_you'));
                    }
                    onClose();
                  })
                }
              >
                {preview.replaces ? uiText('common.update_skill') : uiText('common.add_skill')}
              </Button>
              <Button
                variant="ghost"
                disabled={busy}
                onClick={() => {
                  setPreview(null);
                  setError('');
                }}
              >
                {uiText('common.back')}
              </Button>
            </div>
          </div>
        ) : (
          <form
            className="memory-form"
            onSubmit={(event) => {
              event.preventDefault();
              review({ text });
            }}
          >
            {usable.length > 0 && (
              <Field label={uiText('memory.skills_on_this_computer')}>
                {usable.length > 8 && (
                  <input
                    className="input"
                    type="search"
                    placeholder={uiText('common.search_2')}
                    aria-label={uiText('memory.search_skills_on_this_computer')}
                    value={query}
                    onChange={(event) => setQuery(event.target.value)}
                  />
                )}
                <div
                  className="memory-local-skills"
                  ref={(list) => {
                    if (list) list.scrollTop = scrolled.current;
                  }}
                  onScroll={(event) => {
                    scrolled.current = event.currentTarget.scrollTop;
                  }}
                >
                  {shown.map((skill) => (
                    <Button
                      key={skill.path}
                      type="button"
                      variant="outline"
                      className="memory-local-skill"
                      disabled={busy || skill.added}
                      onClick={() => review({ path: skill.path })}
                    >
                      <span>{skillTitle(skill.name!)}</span>
                      <span className="memory-row-meta">
                        {skill.added
                          ? uiText('common.added')
                          : skill.changed
                            ? uiText('memory.changed_since_you_added_it')
                            : skill.replaces
                              ? uiText('memory.same_name_as_a_skill')
                              : skill.path.split('/').slice(0, 3).join('/')}
                      </span>
                    </Button>
                  ))}
                  {shown.length === 0 && (
                    <p className="memory-meta">{uiText('memory.no_skill_matches')}</p>
                  )}
                </div>
              </Field>
            )}
            {broken.length > 0 && (
              <details className="memory-local-broken">
                <summary className="memory-meta">
                  {broken.length === 1
                    ? uiText('memory.1_file_nod_cant_add')
                    : uiText('memory.files_nod_cant_add', { count: broken.length })}
                </summary>
                <ul>
                  {broken.map((skill) => (
                    <li key={skill.path} className="memory-meta">
                      <span>{skill.path}</span> {skill.problem}
                    </li>
                  ))}
                </ul>
              </details>
            )}
            <Field label={uiText('memory.paste_a_skill_md_or')}>
              <textarea
                className="input memory-skill-body"
                value={text}
                rows={usable.length ? 6 : 12}
                autoFocus
                onChange={(event) => setText(event.target.value)}
              />
            </Field>
            {error && <Notice>{error}</Notice>}
            <Button type="submit" disabled={busy || !text.trim()}>
              {uiText('common.review')}
            </Button>
          </form>
        )}
      </DialogContent>
    </Dialog>
  );
}

function AddSkill({
  onClose,
  onAdd,
}: {
  onClose(): void;
  onAdd(body: { title: string; description: string; body: string }): Promise<void>;
}) {
  useInterfaceLanguage();
  const [title, setTitle] = useState('');
  const [description, setDescription] = useState('');
  const [body, setBody] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  async function submit(event: FormEvent) {
    event.preventDefault();
    setBusy(true);
    setError('');
    try {
      await onAdd({ title: title.trim(), description: description.trim(), body: body.trim() });
      onClose();
    } catch (cause) {
      setError(errorMessage(cause));
      setBusy(false);
    }
  }
  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent className="memory-dialog" aria-describedby={undefined} data-analytics-private>
        <DialogTitle>{uiText('common.new_skill')}</DialogTitle>
        <form className="memory-form" onSubmit={submit}>
          <Field label={uiText('common.name')}>
            <input
              className="input"
              value={title}
              maxLength={64}
              placeholder={uiText('memory.supplier_statement_download')}
              required
              autoFocus
              onChange={(event) => setTitle(event.target.value)}
            />
          </Field>
          <Field label={uiText('memory.when_to_use_it')}>
            <input
              className="input"
              value={description}
              maxLength={skillDescriptionChars}
              placeholder={uiText('memory.use_when_i_ask_for')}
              required
              onChange={(event) => setDescription(event.target.value)}
            />
          </Field>
          <Field label={uiText('common.steps')}>
            <textarea
              className="input memory-skill-body"
              value={body}
              maxLength={skillChars}
              rows={10}
              required
              onChange={(event) => setBody(event.target.value)}
            />
          </Field>
          {error && <Notice>{error}</Notice>}
          <Button
            type="submit"
            disabled={busy || !title.trim() || !description.trim() || !body.trim()}
          >
            {uiText('common.save_skill')}
          </Button>
        </form>
      </DialogContent>
    </Dialog>
  );
}

function AddNote({
  onClose,
  onAdd,
  returnFocus,
}: {
  onClose(): void;
  returnFocus: React.RefObject<HTMLButtonElement | null>;
  onAdd(body: { area: MemoryArea; text: string; expires?: string }): Promise<void>;
}) {
  useInterfaceLanguage();
  const format = useDateFormat();
  const [area, setArea] = useState<MemoryArea>('about');
  const [text, setText] = useState('');
  const [expires, setExpires] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  async function submit(event: FormEvent) {
    event.preventDefault();
    setBusy(true);
    setError('');
    try {
      await onAdd({ area, text: text.trim(), ...(expires ? { expires } : {}) });
      onClose();
    } catch (cause) {
      setError(errorMessage(cause));
      setBusy(false);
    }
  }
  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent
        className="memory-dialog"
        data-analytics-private
        finalFocus={() => (returnFocus.current?.isConnected ? returnFocus.current : false)}
      >
        <DialogTitle>{uiText('memory.add_a_note')}</DialogTitle>
        <form className="memory-form" onSubmit={submit}>
          <Field label={uiText('common.note')}>
            <textarea
              className="input"
              value={text}
              maxLength={noteChars}
              rows={3}
              placeholder={uiText('memory.i_prefer_an_aisle_seat')}
              autoFocus
              onChange={(event) => setText(event.target.value)}
            />
          </Field>
          <Field label={uiText('common.category')}>
            <Select
              className="input memory-short-input"
              options={memoryAreas.map((value) => ({
                value,
                label: uiText(`memory.area_${value}`),
              }))}
              value={area}
              onValueChange={setArea}
            />
          </Field>
          <Field
            label={uiText('common.keep_until')}
            hint={uiText('memory.optional_after_this_date_the')}
          >
            <input
              className="input memory-short-input"
              type="date"
              value={expires}
              min={dayKey(Date.now(), format)}
              onChange={(event) => setExpires(event.target.value)}
            />
          </Field>
          {error && <Notice>{error}</Notice>}
          <div className="dialog-actions">
            <Button variant="ghost" disabled={busy} onClick={onClose}>
              {uiText('common.cancel')}
            </Button>
            <Button type="submit" disabled={busy || !text.trim()}>
              {busy ? uiText('common.adding') : uiText('common.add_note')}
            </Button>
          </div>
        </form>
      </DialogContent>
    </Dialog>
  );
}

function ImportNotes({
  onClose,
  onFinish,
  onImport,
  onSkills,
}: {
  onClose(): void;
  onFinish(): void;
  onSkills?(): void;
  onImport(notes: ImportedNote[]): Promise<MemoryImported | undefined>;
}) {
  useInterfaceLanguage();
  const answer = useRef<HTMLTextAreaElement>(null);
  const prompt = useRef<HTMLPreElement>(null);
  const copyButton = useRef<HTMLButtonElement>(null);
  const [text, setText] = useState('');
  const [reviewing, setReviewing] = useState(false);
  const [removed, setRemoved] = useState<ReadonlySet<number>>(new Set());
  const [copied, setCopied] = useState(false);
  const [result, setResult] = useState<MemoryImported>();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const notes = parseMemoryImport(text);
  const kept = notes.filter((_, index) => !removed.has(index));
  async function copy() {
    setError('');
    try {
      await navigator.clipboard.writeText(memoryImportPrompt);
      setCopied(true);
      answer.current?.focus();
    } catch {
      if (prompt.current) window.getSelection()?.selectAllChildren(prompt.current);
      setError(uiText('memory.could_not_copy_to_the'));
    }
  }
  function change(event: ChangeEvent<HTMLTextAreaElement>) {
    const value = event.target.value;
    setText(value);
    setRemoved(new Set());
    if (
      (event.nativeEvent as InputEvent).inputType === 'insertFromPaste' &&
      parseMemoryImport(value).length
    )
      setReviewing(true);
  }
  function toggle(index: number) {
    const next = new Set(removed);
    if (!next.delete(index)) next.add(index);
    setRemoved(next);
  }
  async function submit(event: FormEvent) {
    event.preventDefault();
    if (!reviewing) return setReviewing(true);
    setBusy(true);
    setError('');
    try {
      setResult(await onImport(kept));
    } catch (cause) {
      setError(errorMessage(cause));
    } finally {
      setBusy(false);
    }
  }
  return (
    <Dialog open onOpenChange={(open) => !open && !busy && onClose()}>
      <DialogContent
        className="memory-dialog memory-import"
        data-analytics-private
        initialFocus={copyButton}
      >
        <DialogTitle>
          {!result
            ? uiText('common.import_memory')
            : result.added
              ? uiText('common.memory_imported')
              : uiText('memory.nothing_new_to_add')}
        </DialogTitle>
        <DialogDescription>
          {result
            ? [
                result.added
                  ? `Nod now knows ${formatNumber(result.added)} more ${result.added === 1 ? 'thing' : 'things'} about you.`
                  : '',
                result.existing
                  ? `${formatNumber(result.existing)} ${result.existing === 1 ? 'was' : 'were'} already saved.`
                  : '',
                result.skipped
                  ? `${formatNumber(result.skipped)} looked like a password or card number, so Nod left ${result.skipped === 1 ? 'it' : 'them'} out.`
                  : '',
              ]
                .filter(Boolean)
                .join(' ')
            : reviewing
              ? uiText('memory.remove_anything_you_dont_want')
              : uiText('memory.copy_this_prompt_into_chatgpt')}
        </DialogDescription>
        {!result && !reviewing && onSkills && (
          <p className="memory-meta">
            {uiText('memory.adding_a_skill_from_another')}{' '}
            <button type="button" className="memory-link" onClick={onSkills}>
              {uiText('memory.import_a_skill')}
            </button>
          </p>
        )}
        {result ? (
          <div className="memory-form">
            <Button autoFocus onClick={onFinish}>
              {uiText('memory.continue_using_nod')}
            </Button>
          </div>
        ) : (
          <form className="memory-form" onSubmit={submit}>
            {reviewing ? (
              <div className="memory-import-review">
                {memoryAreas.map((area) => {
                  const group = notes.flatMap((note, index) =>
                    note.area === area ? [{ ...note, index }] : [],
                  );
                  return group.length ? (
                    <section key={area} className="memory-group">
                      <h3>{uiText(`memory.area_${area}`)}</h3>
                      <ul>
                        {group.map((note) => {
                          const gone = removed.has(note.index);
                          return (
                            <li
                              key={note.index}
                              className={cn('memory-import-note', gone && 'is-removed')}
                            >
                              <span>{note.text}</span>
                              <Button
                                type="button"
                                variant="ghost"
                                size="icon"
                                disabled={busy}
                                aria-label={`${gone ? uiText('common.keep_2') : uiText('common.remove_4_4')} “${note.text}”`}
                                title={gone ? uiText('common.keep_2') : uiText('common.remove_4')}
                                onClick={() => toggle(note.index)}
                              >
                                {gone ? (
                                  <Undo2 size={14} aria-hidden="true" />
                                ) : (
                                  <X size={14} aria-hidden="true" />
                                )}
                              </Button>
                            </li>
                          );
                        })}
                      </ul>
                    </section>
                  ) : null;
                })}
              </div>
            ) : (
              <>
                <div className="memory-import-prompt">
                  <pre ref={prompt} tabIndex={0} role="region" aria-label={uiText('common.prompt')}>
                    {memoryImportPrompt}
                  </pre>
                  <Button
                    ref={copyButton}
                    type="button"
                    variant="outline"
                    size="sm"
                    onClick={() => void copy()}
                  >
                    {copied ? (
                      <Check size={16} aria-hidden="true" />
                    ) : (
                      <Copy size={16} aria-hidden="true" />
                    )}
                    {copied ? uiText('common.copied') : uiText('common.copy_prompt')}
                  </Button>
                </div>
                <textarea
                  ref={answer}
                  className="input"
                  value={text}
                  rows={4}
                  placeholder={uiText('memory.paste_the_answer_here')}
                  aria-label={uiText('common.answer')}
                  onChange={change}
                />
              </>
            )}
            {error && <Notice>{error}</Notice>}
            {(reviewing || text.trim()) && (
              <div className="memory-import-actions">
                {reviewing && (
                  <Button
                    type="button"
                    variant="ghost"
                    disabled={busy}
                    onClick={() => {
                      setReviewing(false);
                      requestAnimationFrame(() => answer.current?.focus());
                    }}
                  >
                    {uiText('common.back')}
                  </Button>
                )}
                <Button type="submit" disabled={busy || !kept.length}>
                  {!kept.length
                    ? reviewing
                      ? uiText('common.import')
                      : uiText('common.review_notes')
                    : `${reviewing ? uiText('common.import') : uiText('common.review')} ${noteCount(kept.length)}`}
                </Button>
              </div>
            )}
          </form>
        )}
      </DialogContent>
    </Dialog>
  );
}

function ReviewCard({
  note,
  queued,
  disabled,
  onKeep,
  onEdit,
  onForget,
  onLater,
}: {
  note: MemoryNote;
  queued: number;
  disabled: boolean;
  onKeep(): Promise<void>;
  onEdit(): void;
  onForget(): Promise<void>;
  onLater(): void;
}) {
  useInterfaceLanguage();
  const format = useDateFormat();
  const [forgetting, setForgetting] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const busyRef = useRef(false);
  const heard = note.sources.map((source) => source.at).find(Boolean) ?? note.updated;
  async function run(action: () => Promise<void>) {
    if (busyRef.current) return;
    busyRef.current = true;
    setBusy(true);
    setError('');
    try {
      await action();
    } catch (cause) {
      setError(errorMessage(cause));
    } finally {
      busyRef.current = false;
      setBusy(false);
    }
  }
  const locked = disabled || busy;
  return (
    <section className="memory-review" aria-labelledby="memory-review-title">
      <div className="memory-review-header">
        <h3 id="memory-review-title">
          {uiText('memory.nod_isnt_sure_about_this')}
          <span>
            {' '}
            ·{' '}
            {queued === 1
              ? uiText('memory.1_to_check')
              : uiText('memory.1_of_to_check', { queued: formatNumber(queued) })}
          </span>
        </h3>
        <Button variant="ghost" size="sm" disabled={locked} onClick={onLater}>
          {uiText('common.later')}
        </Button>
      </div>
      <p className="memory-review-text">{note.text}</p>
      <p className="memory-review-hint">
        {uiText('memory.you_mentioned_it_once_is', { format: formatDayLabel(heard, format) })}
      </p>
      {error && <Notice>{error}</Notice>}
      {forgetting ? (
        <div className="memory-confirm">
          <p>{uiText('memory.forget_this_and_its_earlier')}</p>
          <div className="memory-actions">
            <Button
              variant="destructive"
              size="sm"
              disabled={locked}
              onClick={() => void run(onForget)}
            >
              {uiText('common.forget')}
            </Button>
            <Button
              variant="ghost"
              size="sm"
              disabled={locked}
              onClick={() => setForgetting(false)}
            >
              {uiText('common.cancel')}
            </Button>
          </div>
        </div>
      ) : (
        <div className="memory-actions">
          <Button size="sm" disabled={locked} onClick={() => void run(onKeep)}>
            {uiText('memory.yes_keep_it')}
          </Button>
          <Button variant="ghost" size="sm" disabled={locked} onClick={onEdit}>
            {uiText('common.edit_5')}
          </Button>
          <Button
            variant="ghost"
            size="sm"
            className="memory-forget"
            disabled={locked}
            onClick={() => setForgetting(true)}
          >
            {uiText('common.forget')}
          </Button>
        </div>
      )}
    </section>
  );
}

export function Memory({
  section = 'notes',
  onDone,
  onDirtyChange,
  onOpenSource,
  onOpenSkills,
  importRequest = 0,
  initialView,
  headingId,
}: {
  section?: Section;
  onDone(): void;
  onDirtyChange?(dirty: boolean): void;
  onOpenSource?(messageId: string, view: MemoryNavigationState, botId?: string): void;
  onOpenSkills?(): void;
  importRequest?: number;
  initialView?: MemoryNavigationState;
  headingId?: string;
}) {
  useInterfaceLanguage();
  const skillsSection = section === 'skills';
  const defaultStage: Stage | null = skillsSection ? 'skills' : null;
  const memoryDocument = useMemoryDocument(() => {
    setStage(defaultStage);
    setChosen(undefined);
  });
  const base = memoryDocument.base;
  const { data: view, error: loadError, loading, update } = usePageData<MemoryView>(base);
  const format = useDateFormat();
  const [panel, panelRef] = useState<HTMLDivElement | null>(null);
  const [restoredView] = useState(initialView);
  const [browsing, setBrowsing] = useState(Boolean(initialView));
  const [later, setLater] = useState<string[]>([]);
  const [editing, setEditing] = useState<string | null>(null);
  const [stage, setStage] = useState<Stage | null>(initialView?.stage ?? defaultStage);
  const [query, setQuery] = useState(initialView?.query ?? '');
  const [chosen, setChosen] = useState<Selection | undefined>(initialView?.selection);
  const [adding, setAdding] = useState(false);
  const [creating, setCreating] = useState(false);
  const [importing, setImporting] = useState(false);
  const importButton = useRef<HTMLButtonElement>(null);
  const addButton = useRef<HTMLButtonElement>(null);
  const [settingError, setSettingError] = useState('');
  const [exporting, setExporting] = useState(false);
  const [dirty, setDirty] = useState(false);
  const [saving, setSaving] = useState(0);
  const scrolled = useRef(0);
  const scrollPositions = useRef(new Map<string, number>());
  useEffect(() => {
    const scroller = scrollParent(panel);
    if (!scroller) return;
    const onScroll = () => {
      scrolled.current = scroller.scrollTop;
    };
    onScroll();
    scroller.addEventListener('scroll', onScroll, { passive: true });
    return () => scroller.removeEventListener('scroll', onScroll);
  }, [panel]);
  const requests = useRef(new Set<AbortController>());
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      for (const request of requests.current) request.abort();
      requests.current.clear();
    };
  }, []);
  useEffect(() => {
    if (importRequest) setImporting(true);
  }, [importRequest]);
  useSettingsDraft(`${skillsSection ? 'skills' : 'memory'}-operations`, {
    changes: [],
    busy: saving > 0 || exporting,
    save: async () => false,
    discard: () => {},
  });
  const locked = dirty || saving > 0;
  function openSource(messageId: string, botId?: string) {
    if (onOpenSource)
      onOpenSource(
        messageId,
        {
          stage,
          query,
          selection: selectionRef.current ?? null,
        },
        botId,
      );
    else focusMessage(messageId, botId);
  }
  useEffect(() => {
    onDirtyChange?.(dirty || saving > 0 || exporting);
    return () => onDirtyChange?.(false);
  }, [dirty, saving, exporting, onDirtyChange]);

  async function send(path: string, method: string, body?: object) {
    const request = new AbortController();
    requests.current.add(request);
    setSaving((count) => count + 1);
    try {
      const next = await api<MemoryUpdate>(path, {
        method,
        signal: request.signal,
        ...(body ? { body: JSON.stringify(body) } : {}),
      });
      if (!mounted.current || request.signal.aborted)
        throw new DOMException(uiText('common.request_cancelled'), 'AbortError');
      update(() => next);
      return next;
    } finally {
      requests.current.delete(request);
      if (mounted.current) setSaving((count) => count - 1);
    }
  }
  async function setting(body: { saving?: boolean; sensitive?: boolean }) {
    setSettingError('');
    await send(base, 'PATCH', body).catch((cause) => setSettingError(errorMessage(cause)));
  }
  function filter(next: Stage | null) {
    setStage(next ?? defaultStage);
    setChosen(undefined);
  }

  const counts = {
    tentative: 0,
    observed: 0,
    stated: 0,
    archive: (skillsSection ? view?.skillArchive.length : view?.archive.length) ?? 0,
    skills:
      (view?.skills.length ?? 0) +
      (view?.addedSkills.length ?? 0) +
      (view?.builtInSkills.length ?? 0),
  } satisfies Record<Stage, number>;
  for (const note of view?.notes ?? []) counts[note.status]++;
  const search = query.trim().toLocaleLowerCase();
  const matches = (text: string) => !search || text.toLocaleLowerCase().includes(search);
  const notes = (view?.notes ?? []).filter(
    (note) => (!stage || stage === note.status) && matches(note.text),
  );
  const archive =
    stage === 'archive' && !skillsSection
      ? (view?.archive ?? []).filter((item) => matches(item.text))
      : [];
  const matchesSkill = (item: { name: string; description: string; body: string }) =>
    matches(`${item.name} ${skillTitle(item.name)} ${item.description} ${item.body}`);
  const skillArchive =
    stage === 'archive' && skillsSection ? (view?.skillArchive ?? []).filter(matchesSkill) : [];
  const skills = stage === 'skills' ? (view?.skills ?? []).filter(matchesSkill) : [];
  const added = stage === 'skills' ? (view?.addedSkills ?? []).filter(matchesSkill) : [];
  const builtIn = stage === 'skills' ? (view?.builtInSkills ?? []).filter(matchesSkill) : [];
  const items: NonNullable<Selection>[] =
    stage === 'archive'
      ? [
          ...archive.map((item) => ({ archived: archivedKey(item) })),
          ...skillArchive.map((item) => ({ archivedSkill: archivedSkillKey(item) })),
        ]
      : stage === 'skills'
        ? [
            ...skills.map((item) => ({ skill: item.name })),
            ...added.map((item) => ({ addedSkill: item.name })),
            ...builtIn.map((item) => ({ builtIn: item.name })),
          ]
        : memoryAreas.flatMap((area) =>
            notes.filter((note) => note.area === area).map((note) => ({ note: note.path })),
          );
  const visible = items.map((item) => JSON.stringify(item));
  const listed = (value: NonNullable<Selection>) => visible.includes(JSON.stringify(value));
  if (view && chosen && !locked && !listed(chosen)) setChosen(undefined);
  const selection = chosen === undefined || (!locked && chosen && !listed(chosen)) ? null : chosen;
  const note =
    selection && 'note' in selection
      ? view?.notes.find((n) => n.path === selection.note)
      : undefined;
  const archived =
    selection && 'archived' in selection
      ? view?.archive.find((item) => archivedKey(item) === selection.archived)
      : undefined;
  const skill =
    selection && 'skill' in selection
      ? view?.skills.find((item) => item.name === selection.skill)
      : undefined;
  const archivedSkill =
    selection && 'archivedSkill' in selection
      ? view?.skillArchive.find((item) => archivedSkillKey(item) === selection.archivedSkill)
      : undefined;
  const addedSkill =
    selection && 'addedSkill' in selection
      ? view?.addedSkills.find((item) => item.name === selection.addedSkill)
      : selection && 'skill' in selection && !skill
        ? view?.addedSkills.find((item) => item.name === selection.skill)
        : undefined;
  const builtInSkill =
    selection && 'builtIn' in selection
      ? view?.builtInSkills.find((item) => item.name === selection.builtIn)
      : undefined;
  const onlyActiveSkills = skillsSection && stage === 'skills' && counts.archive === 0;
  const pageMode = Boolean(
    note || archived || skill || archivedSkill || addedSkill || builtInSkill,
  );
  if (!pageMode && editing) setEditing(null);
  const back = () => setChosen(null);
  const unsure = (view?.notes ?? []).filter((item) => item.status === 'tentative');
  const queue = unsure.filter((item) => !later.includes(item.path));
  const opened = pageMode ? JSON.stringify(selection) : '';
  const openedRow = useRef<{ key: string; index: number } | null>(null);
  const screen = `${browsing}:${stage}:${pageMode}`;
  const depth = pageMode ? 3 : !browsing ? 0 : stage === 'archive' ? 2 : 1;
  const shownScreen = useRef({ screen, depth });
  useLayoutEffect(() => {
    const shown = shownScreen.current;
    if (shown.screen === screen) return;
    shownScreen.current = { screen, depth };
    scrollPositions.current.set(shown.screen, scrolled.current);
    const scroller = scrollParent(panel);
    if (scroller && panel?.getClientRects().length) {
      scroller.scrollTop = depth < shown.depth ? (scrollPositions.current.get(screen) ?? 0) : 0;
      scrolled.current = scroller.scrollTop;
    }
    if (headingId && !pageMode && !openedRow.current)
      document.getElementById(headingId)?.focus({ preventScroll: true });
  }, [screen, depth, headingId, panel]);
  useEffect(() => {
    if (!panel || !opened) return;
    openedRow.current = editing ? null : { key: opened, index: visible.indexOf(opened) };
    const frame = requestAnimationFrame(() => {
      (
        panel.querySelector<HTMLElement>('.memory-detail textarea') ??
        panel.querySelector<HTMLElement>(
          '.memory-detail .memory-item-title, .memory-detail .memory-text',
        ) ??
        panel.querySelector<HTMLElement>('.memory-detail .memory-back')
      )?.focus({ preventScroll: true });
    });
    return () => cancelAnimationFrame(frame);
  }, [opened, panel]);
  useEffect(() => {
    if (!panel || opened || locked || !openedRow.current) return;
    const { key, index } = openedRow.current;
    const frame = requestAnimationFrame(() => {
      openedRow.current = null;
      const rows = panel.querySelectorAll<HTMLElement>('.memory-row');
      const view = scrollParent(panel)?.getBoundingClientRect();
      const row = rows[visible.indexOf(key)];
      const place = row?.getBoundingClientRect();
      const target =
        (place && view && place.bottom > view.top && place.top < view.bottom
          ? row
          : rows[Math.min(index, rows.length - 1)]) ??
        panel.querySelector<HTMLElement>('.memory-search input');
      target?.focus({ preventScroll: true });
      target?.scrollIntoView?.({ block: 'nearest' });
    });
    return () => cancelAnimationFrame(frame);
  }, [opened, locked, panel]);
  useHistoryEntry<MemoryNavigationState>(pageMode ? { stage, query, selection } : null, (shown) => {
    if (!shown) {
      if (!locked) return back();
      window.history.forward();
      confirmNavigation(back);
    } else if (!locked) {
      setBrowsing(true);
      setStage(shown.stage);
      setQuery(shown.query);
      setChosen(shown.selection);
    }
  });
  const selectionRef = useRef(selection);
  selectionRef.current = selection;
  const detailDirty = useCallback((next: boolean) => {
    if (next && selectionRef.current) setChosen(selectionRef.current);
    setDirty(next);
  }, []);

  const row = (item: MemoryNote) => (
    <button
      key={item.path}
      type="button"
      className="memory-row is-plain"
      disabled={locked}
      onClick={() => setChosen({ note: item.path })}
    >
      <span className="memory-row-text">{item.text}</span>
      <span className="memory-row-meta">
        {item.status === 'tentative' ? (
          <span className="memory-unsure">{stageLabel.tentative}</span>
        ) : item.expires ? (
          uiText('common.until_2', { format: formatCalendarDate(item.expires, format) })
        ) : (
          formatCalendarDate(item.updated, format)
        )}
      </span>
      <ChevronRight size={16} aria-hidden="true" className="memory-row-chevron" />
    </button>
  );

  const list =
    stage === 'skills' ? (
      skills.length || added.length || builtIn.length ? (
        [
          ...skills.map((item) => (
            <button
              key={item.name}
              type="button"
              className="memory-row"
              disabled={locked}
              onClick={() => setChosen({ skill: item.name })}
            >
              <MemoryMark stage="skills" />
              <span className="memory-row-text">{skillTitle(item.name)}</span>
              <span className="memory-row-meta">{formatDayLabel(item.updated, format)}</span>
            </button>
          )),
          ...added.map((item) => (
            <button
              key={`added:${item.name}`}
              type="button"
              className="memory-row"
              disabled={locked}
              onClick={() => setChosen({ addedSkill: item.name })}
            >
              <MemoryMark stage="skills" />
              <span className="memory-row-text">{skillTitle(item.name)}</span>
              <span className="memory-row-meta">
                {item.inUse ? uiText('common.added') : uiText('memory.needs_your_ok')}
              </span>
            </button>
          )),
          ...builtIn.map((item) => (
            <button
              key={`built-in:${item.name}`}
              type="button"
              className="memory-row"
              disabled={locked}
              onClick={() => setChosen({ builtIn: item.name })}
            >
              <MemoryMark stage="skills" />
              <span className={cn('memory-row-text', !item.enabled && 'is-muted')}>
                {skillTitle(item.name)}
              </span>
              <span className="memory-row-meta">
                {item.enabled ? uiText('common.built_in') : uiText('common.off')}
              </span>
            </button>
          )),
        ]
      ) : (
        <p className="memory-empty">
          {search ? uiText('common.nothing_here') : uiText('memory.nothing_yet_nod_writes_one')}
        </p>
      )
    ) : stage === 'archive' ? (
      archive.length || skillArchive.length ? (
        [
          ...archive.map((item) => (
            <button
              key={archivedKey(item)}
              type="button"
              className="memory-row is-plain"
              disabled={locked}
              onClick={() => setChosen({ archived: archivedKey(item) })}
            >
              <span className="memory-row-text is-muted">{item.text}</span>
              <span className="memory-row-meta">{reasons[item.reason]}</span>
              <ChevronRight size={16} aria-hidden="true" className="memory-row-chevron" />
            </button>
          )),
          ...skillArchive.map((item) => (
            <button
              key={archivedSkillKey(item)}
              type="button"
              className="memory-row"
              disabled={locked}
              onClick={() => setChosen({ archivedSkill: archivedSkillKey(item) })}
            >
              <MemoryMark stage="archive" />
              <span className="memory-row-text is-muted">{skillTitle(item.name)}</span>
              <span className="memory-row-meta">{uiText('common.skill')}</span>
            </button>
          )),
        ]
      ) : (
        <p className="memory-empty">
          {search ? uiText('common.nothing_here') : uiText('common.nothing_archived')}
        </p>
      )
    ) : notes.length ? (
      memoryAreas.map((area) => {
        const group = notes.filter((n) => n.area === area);
        return group.length ? (
          <div key={area} className="memory-group">
            <h4>{uiText(`memory.area_${area}`)}</h4>
            {group.map(row)}
          </div>
        ) : null;
      })
    ) : (
      <p className="memory-empty">
        {search ? uiText('common.nothing_here') : uiText('memory.nothing_yet_tell_nod_something')}
      </p>
    );

  const detail = note ? (
    <NoteDetail
      key={note.path}
      note={note}
      onOpenSource={openSource}
      startEditing={editing === note.path}
      onDirtyChange={detailDirty}
      history={(view?.archive ?? []).filter(
        (item) => item.path === note.path || item.by === note.path,
      )}
      onBack={back}
      onChange={async (body) => {
        await send(`${base}/notes/${note.path}`, 'PATCH', body);
      }}
      onArchive={async () => {
        await send(`${base}/notes/${note.path}/archive`, 'POST');
        setChosen(undefined);
      }}
      onForget={async () => {
        await send(`${base}/notes/${note.path}`, 'DELETE');
        setChosen(undefined);
      }}
      onShare={
        memoryDocument.agent
          ? async () => {
              await send(`${base}/notes/${note.path}/share`, 'POST');
              setChosen(undefined);
            }
          : undefined
      }
    />
  ) : archived ? (
    <ArchivedDetail
      key={archivedKey(archived)}
      item={archived}
      onOpenSource={openSource}
      onBack={back}
      onRestore={async () => {
        const next = await send(`${base}/archive/restore`, 'POST', {
          path: archived.path,
          archived: archived.archived,
        });
        setStage(null);
        setChosen(next.path ? { note: next.path } : undefined);
      }}
      onForget={async () => {
        await send(`${base}/archive/forget`, 'POST', {
          path: archived.path,
          archived: archived.archived,
        });
        setChosen(undefined);
      }}
    />
  ) : skill ? (
    <SkillDetail
      key={skill.name}
      skill={skill}
      onOpenSource={openSource}
      onDirtyChange={detailDirty}
      onBack={back}
      onChange={async (body) => {
        await send(`/api/memory/skills/${encodeURIComponent(skill.name)}`, 'PATCH', body);
      }}
      onRestore={async (version) => {
        await send(`/api/memory/skills/${encodeURIComponent(skill.name)}/restore`, 'POST', {
          version,
        });
      }}
      onForget={async () => {
        await send(`/api/memory/skills/${encodeURIComponent(skill.name)}`, 'DELETE');
        setChosen(undefined);
      }}
    />
  ) : builtInSkill ? (
    <BuiltInSkillDetail
      key={builtInSkill.name}
      skill={builtInSkill}
      onBack={back}
      onSwitch={async (enabled) => {
        await send(`/api/memory/builtin-skills/${encodeURIComponent(builtInSkill.name)}`, 'PUT', {
          enabled,
        });
      }}
      onCopy={async () => {
        const next = await send('/api/memory/skills', 'POST', {
          title: uiText('common.copy_2', { name: skillTitle(builtInSkill.name) }),
          description: builtInSkill.description,
          body: builtInSkill.body,
        });
        setChosen(next.path ? { skill: next.path } : undefined);
      }}
    />
  ) : addedSkill ? (
    <AddedSkillDetail
      key={addedSkill.name}
      skill={addedSkill}
      onBack={back}
      onConfirm={async () => {
        await send(
          `/api/memory/added-skills/${encodeURIComponent(addedSkill.name)}/confirm`,
          'POST',
          {
            hash: addedSkill.hash,
          },
        );
      }}
      onForget={async () => {
        await send(`/api/memory/added-skills/${encodeURIComponent(addedSkill.name)}`, 'DELETE');
        setChosen(undefined);
      }}
      onUpdate={async (hash) => {
        await send('/api/memory/added-skills', 'POST', { name: addedSkill.name, hash });
      }}
    />
  ) : archivedSkill ? (
    <ArchivedDetail
      key={archivedSkillKey(archivedSkill)}
      item={archivedSkill}
      onOpenSource={openSource}
      onBack={back}
      onRestore={async (newName) => {
        const next = await send('/api/memory/skill-archive/restore', 'POST', {
          name: archivedSkill.name,
          archived: archivedSkill.archived,
          ...(newName ? { as: newName } : {}),
        });
        setStage('skills');
        setChosen(next.path ? { skill: next.path } : undefined);
      }}
      onForget={async () => {
        await send('/api/memory/skill-archive/forget', 'POST', {
          name: archivedSkill.name,
          archived: archivedSkill.archived,
        });
        setChosen(undefined);
      }}
    />
  ) : null;

  const exportMemory = () => {
    setExporting(true);
    setSettingError('');
    downloadExport(`${base}/export`, 'nod-memory.md')
      .catch((cause) => setSettingError(errorMessage(cause)))
      .finally(() => setExporting(false));
  };
  const listRegion = <div className="memory-list">{list}</div>;
  const searchField = (
    <SearchField
      className="memory-search"
      type="search"
      value={query}
      placeholder={uiText('common.search_2')}
      aria-label={skillsSection ? uiText('common.search_skills') : uiText('common.search_memory')}
      disabled={locked}
      onChange={(event) => setQuery(event.target.value)}
    />
  );
  const inArchive = stage === 'archive';
  const listTitle = inArchive ? uiText('common.archived_2') : uiText('common.nods_memory');
  const reviewNote = queue[0];
  const notesScreen = !browsing ? (
    <>
      <h2 id={headingId} tabIndex={-1} className="settings-page-title">
        {uiText('common.memory')}
      </h2>
      {memoryDocument.picker(locked)}
      {settingError && <Notice>{settingError}</Notice>}
      {view?.maintenanceFailure && (
        <Notice>
          {uiText('memory.memory_maintenance_failed', {
            format: formatDayLabel(view.maintenanceFailure.at, format),
            message: view.maintenanceFailure.message,
          })}
        </Notice>
      )}
      {view && (
        <>
          <section className="account-region">
            <SettingRow
              label={uiText('memory.save_memories_from_chats')}
              description={uiText('memory.nod_saves_facts_preferences_and')}
            >
              <Switch
                checked={view.saving}
                disabled={saving > 0}
                aria-label={uiText('memory.save_memories_from_chats')}
                onCheckedChange={(saving) => void setting({ saving })}
              />
            </SettingRow>
            {!memoryDocument.agent && (
              <SettingRow
                label={uiText('memory.include_sensitive_topics')}
                description={uiText('memory.health_religion_politics_and_other')}
              >
                <Switch
                  checked={view.sensitive}
                  disabled={saving > 0}
                  aria-label={uiText('memory.include_sensitive_topics')}
                  onCheckedChange={(sensitive) => void setting({ sensitive })}
                />
              </SettingRow>
            )}
          </section>
          <section className="account-region">
            <SettingRow
              label={uiText('common.nods_memory')}
              description={
                <>
                  {uiText('memory.see_add_change_or_forget')}
                  {unsure.length > 0 && (
                    <span className="memory-unsure memory-unsure-count">
                      {uiText('memory.nod_isnt_sure_about', { count: formatNumber(unsure.length) })}
                    </span>
                  )}
                </>
              }
            >
              <Button
                variant="secondary"
                size="sm"
                disabled={locked}
                onClick={() => {
                  setBrowsing(true);
                  setStage(null);
                  setQuery('');
                  setChosen(undefined);
                  setLater([]);
                }}
              >
                {uiText('common.open')}
              </Button>
            </SettingRow>
            <SettingRow
              label={uiText('memory.bring_memory_from_another_assistant')}
              description={uiText('memory.nod_gives_you_a_prompt')}
            >
              <Button
                ref={importButton}
                variant="secondary"
                size="sm"
                disabled={locked}
                onClick={() => setImporting(true)}
              >
                {uiText('common.import')}
              </Button>
            </SettingRow>
            <SettingRow
              label={uiText('common.export_memory')}
              description={uiText('memory.download_everything_nod_remembers_as')}
            >
              <Button
                variant="secondary"
                size="sm"
                disabled={locked || exporting}
                onClick={exportMemory}
              >
                {uiText('common.download')}
              </Button>
            </SettingRow>
          </section>
        </>
      )}
    </>
  ) : pageMode ? (
    <>
      <h2 id={headingId} tabIndex={-1} className="sr-only">
        {listTitle}
      </h2>
      {detail}
    </>
  ) : (
    <>
      <Button
        variant="ghost"
        size="sm"
        className="memory-back"
        disabled={locked}
        onClick={() => {
          if (inArchive) filter(null);
          else {
            setBrowsing(false);
            setQuery('');
          }
        }}
      >
        <ChevronLeft size={16} aria-hidden="true" />
        {inArchive ? uiText('common.nods_memory') : uiText('common.memory')}
      </Button>
      <div className="memory-title">
        <h2 id={headingId} tabIndex={-1} className="settings-page-title">
          {listTitle}
        </h2>
        <div className="memory-title-actions">
          {searchField}
          {!inArchive && (
            <Button
              ref={addButton}
              variant="secondary"
              size="sm"
              disabled={locked}
              onClick={() => setAdding(true)}
            >
              {uiText('common.add_2')}
            </Button>
          )}
        </div>
      </div>
      {memoryDocument.picker(locked)}
      {settingError && <Notice>{settingError}</Notice>}
      {inArchive ? (
        <p className="memory-intro">{uiText('memory.replaced_expired_or_not_mentioned')}</p>
      ) : (
        <>
          {reviewNote && !search && (
            <ReviewCard
              key={reviewNote.path}
              note={reviewNote}
              queued={queue.length}
              disabled={locked}
              onKeep={async () => {
                await send(`${base}/notes/${reviewNote.path}`, 'PATCH', { confirm: true });
              }}
              onEdit={() => {
                setEditing(reviewNote.path);
                setChosen({ note: reviewNote.path });
              }}
              onForget={async () => {
                await send(`${base}/notes/${reviewNote.path}`, 'DELETE');
              }}
              onLater={() => setLater((paths) => [...paths, reviewNote.path])}
            />
          )}
        </>
      )}
      {listRegion}
      {!inArchive && counts.archive > 0 && (
        <button
          type="button"
          className="memory-archive-link"
          disabled={locked}
          onClick={() => filter('archive')}
        >
          <FileArchive size={16} aria-hidden="true" className="memory-row-chevron" />
          <span>{uiText('common.archived_3')}</span>
          <span className="memory-row-meta">{formatNumber(counts.archive)}</span>
          <ChevronRight size={16} aria-hidden="true" className="memory-row-chevron" />
        </button>
      )}
    </>
  );

  return (
    <BackLabel.Provider value={skillsSection ? uiText('section.skills') : listTitle}>
      <div className="memory-panel" ref={panelRef} data-analytics-private>
        {!skillsSection ? (
          view ? (
            notesScreen
          ) : (
            <>
              <h2 id={headingId} tabIndex={-1} className="settings-page-title">
                {uiText('common.memory')}
              </h2>
              {loadError && (
                <Notice>{uiText('memory.could_not_load_your_memory', { loadError })}</Notice>
              )}
              {loading && <Loading label={uiText('common.loading_memory')} />}
            </>
          )
        ) : !view ? (
          <>
            {loadError && (
              <Notice>{uiText('memory.could_not_load_your_skills', { loadError })}</Notice>
            )}
            {loading && <Loading label={uiText('common.loading_skills')} />}
          </>
        ) : pageMode ? (
          detail
        ) : (
          <>
            {settingError && <Notice>{settingError}</Notice>}
            <div className="memory-bar">
              {searchField}
              <Button
                ref={importButton}
                variant="ghost"
                size="sm"
                aria-label={uiText('common.import')}
                title={uiText('common.import')}
                disabled={locked}
                onClick={() => setImporting(true)}
              >
                <Import size={16} aria-hidden="true" />
                <span className="memory-bar-label">{uiText('common.import')}</span>
              </Button>
              <Button size="sm" disabled={locked} onClick={() => setCreating(true)}>
                <Plus size={16} aria-hidden="true" />
                {uiText('common.new_skill')}
              </Button>
            </div>
            {!onlyActiveSkills && (
              <Stages counts={counts} selected={stage} onSelect={filter} disabled={locked} />
            )}
            {stage && !onlyActiveSkills && (
              <p className="memory-hint">{skillStages.find((item) => item.id === stage)?.hint}</p>
            )}
            {listRegion}
          </>
        )}
        {adding && (
          <AddNote
            returnFocus={addButton}
            onClose={() => setAdding(false)}
            onAdd={async (body) => {
              const next = await send(`${base}/notes`, 'POST', body);
              setStage(null);
              setQuery('');
              setChosen(next.path ? { note: next.path } : undefined);
            }}
          />
        )}
        {creating && (
          <AddSkill
            onClose={() => setCreating(false)}
            onAdd={async (body) => {
              const next = await send('/api/memory/skills', 'POST', body);
              setStage('skills');
              setQuery('');
              setChosen(next.path ? { skill: next.path } : undefined);
            }}
          />
        )}
        {importing && skillsSection && (
          <ImportSkill
            onClose={() => {
              setImporting(false);
              requestAnimationFrame(() => importButton.current?.focus());
            }}
            onAdd={async (body) => {
              const next = await send('/api/memory/added-skills', 'POST', body);
              setStage('skills');
              setQuery('');
              setChosen(next.path ? { addedSkill: next.path } : undefined);
            }}
          />
        )}
        {importing && !skillsSection && (
          <ImportNotes
            onClose={() => {
              setImporting(false);
              requestAnimationFrame(() => importButton.current?.focus());
            }}
            onFinish={() => {
              setImporting(false);
              onDone();
            }}
            onSkills={
              onOpenSkills &&
              (() => {
                setImporting(false);
                onOpenSkills();
              })
            }
            onImport={async (notes) => {
              const next = await send(`${base}/import`, 'POST', { notes });
              setStage(null);
              setQuery('');
              setChosen(undefined);
              return next.imported;
            }}
          />
        )}
      </div>
    </BackLabel.Provider>
  );
}
