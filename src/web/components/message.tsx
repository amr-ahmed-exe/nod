import {
  lazy,
  memo,
  Suspense,
  useCallback,
  useContext,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from 'react';
import { Menu } from '@base-ui/react/menu';
import { Popover } from '@base-ui/react/popover';
import { parseClayAvatar } from '../../shared/clay-avatar';
import { TaskMark } from './task-mark';
import { ChatBot, ChatBots, botIdOf, botPath, focusMessage } from '../lib/bots';
import type { Bot } from '../../shared/bots';
import { navigate } from '../lib/navigation';
import { openWork } from '../lib/open-work';
import { createPortal } from 'react-dom';
import { CalendarClock, Copy, Check, CornerUpLeft, Ellipsis, SmilePlus } from './common-icons';
import Markdown, { type Components } from 'react-markdown';
import remarkGfm from 'remark-gfm';
import type rehypeRaw from 'rehype-raw';
import rehypeSanitize from 'rehype-sanitize';
import { messageSchema } from '../lib/message-schema';
import { choiceAnswerText, splitQuestion } from '../../shared/answer-text';
import type { Activity, Message, Schedule } from '../../shared/contracts';
import { usePageData } from '../hooks/use-page-data';
import { schedulesPath } from '../lib/schedule-reconciliation';
import { describeModelFailure, modelFailureAlternative } from '../lib/model-quota';
import { ModelFailureCard, type ModelRecovery } from './model-failure';
import { LiveLine } from './live-line';
import { ModelNoteLine, ReceiptLine } from './message-extras';
import { reactionEmoji } from '../../shared/emoji';
import { usePresentations } from '../hooks/use-presentations';
import { Button, Loading, Notice, PopoverPositioner, PopoverRoot } from './ui';
import { ActionMenuItem, ActionMenuPopup, focusMenuItem, useActionMenu } from './action-menu';
import { errorMessage, post } from '../lib/api';
import {
  analyticsForCurrentSession,
  captureAnalytics,
  type AnalyticsProperties,
} from '../lib/analytics';
import {
  messageLinkText,
  messageSetupLinks,
  safeMessageLink,
  setupLink,
} from '../lib/message-links';
import {
  isPlainParagraph,
  textDirection,
  rehypeDropBlankMessage,
  rehypeTextDirection,
  rehypeLocalLinks,
  rehypeMessageBreaks,
  markdownBlocks,
  remarkLinkDestinations,
} from '../lib/markdown';
import { nextReaction, reactionName } from '../lib/reactions';
const SetupActions = lazy(() =>
  Promise.all([
    import('./setup-link'),
    import.meta.env?.SSR === false && import('./app-discovery-dialog.css'),
    import.meta.env?.SSR === false && import('./app-connection-dialog.css'),
  ]).then(([m]) => ({ default: m.SetupActions })),
);
import { TelegramChatLink, useTelegramChatUrl } from './telegram-chat-link';
import { loadAttachmentStyles, messageFiles } from './attachment-files';

const BrowserHandoff = lazy(() =>
  import('./browser-handoff').then((m) => ({ default: m.BrowserHandoff })),
);
import { AudioPlayer } from './media-players';
import { ChoiceAnswer } from './choice';
import type { AnswerChoicesProps } from './answer-choices';
import { ApprovalCard, ApprovalChoiceCard, ApprovalFields, CodeRequestCard } from './action-card';
import {
  MessageExternalLink,
  MessageLinkTooltip,
  useMessageLinkPreview,
} from './message-link-tooltip';
import { Tooltip, TooltipGroup, TooltipTrigger } from './tooltip';
import type { ImagePreview } from './attachment-images';
import { CardPickContext, type CardPick } from './card-pick-context';
import { formatFullDateTime, formatTime, useDateFormat } from '../lib/date-format';
import { copyContent, selectedText } from '../lib/clipboard';
import { MessageAgent } from './chat-room';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

const Choices = lazy(() => {
  useInterfaceLanguage();
  return import('./answer-choices').then(
    (m) => ({ default: m.AnswerChoices }),
    (cause: unknown) => ({
      default: () => (
        <Notice kind="error">
          {uiText('message.could_not_load_the_choices', { cause: errorMessage(cause) })}
        </Notice>
      ),
    }),
  );
});

export function AnswerChoices(props: AnswerChoicesProps) {
  return (
    <Suspense fallback={<div aria-busy="true">{props.title}</div>}>
      <Choices {...props} />
    </Suspense>
  );
}

const AttachmentList = lazy(() => {
  useInterfaceLanguage();
  return Promise.all([import('./attachment-card'), loadAttachmentStyles()]).then(
    ([module]) => ({ default: module.MessageAttachments }),
    (cause) => ({
      default: ({ attachments }: Pick<Message, 'attachments'>) => (
        <div className="message-attachments">
          <Notice kind="error">
            {uiText('message.nod_could_not_load_the', { cause: errorMessage(cause) })}
          </Notice>
          {messageFiles(attachments).map((item) => (
            <a key={item.id} href={item.url} download={item.name}>
              {item.name}
            </a>
          ))}
        </div>
      ),
    }),
  );
});
function MessageAttachments({ attachments }: Pick<Message, 'attachments'>) {
  return (
    <Suspense fallback={<span aria-busy="true">…</span>}>
      <AttachmentList attachments={attachments} />
    </Suspense>
  );
}

const BugReportCard = lazy(() =>
  import('./bug-report-card').then((m) => ({ default: m.BugReportCard })),
);
const BugReportNotice = lazy(() =>
  import('./bug-report-card').then((m) => ({ default: m.BugReportNotice })),
);
const ScheduleRunTrack = lazy(() =>
  import('./schedule-run').then((m) => ({ default: m.ScheduleRunTrack })),
);

function CopyBlock({ children, table = false }: { children: React.ReactNode; table?: boolean }) {
  useInterfaceLanguage();
  const content = useRef<HTMLDivElement>(null);
  const [status, setStatus] = useState('');
  useEffect(() => {
    if (!status) return;
    const timer = setTimeout(() => setStatus(''), 3000);
    return () => clearTimeout(timer);
  }, [status]);
  return (
    <div className="message-copy-block" ref={content}>
      {children}
      <Tooltip
        content={
          status === 'Copied'
            ? uiText('common.copied')
            : table
              ? uiText('common.copy_table')
              : uiText('common.copy_code')
        }
      >
        <button
          type="button"
          className="copy-block"
          onClick={() => {
            const element = content.current?.querySelector<HTMLElement>(table ? 'table' : 'pre');
            void copyContent(element?.textContent ?? '', table ? element : undefined)
              .then(() => setStatus(uiText('common.copied')))
              .catch(() => setStatus(uiText('message.could_not_copy_select_the')));
          }}
          aria-label={
            status === 'Copied'
              ? uiText('common.copied')
              : table
                ? uiText('common.copy_table')
                : uiText('common.copy_code')
          }
        >
          {status === 'Copied' ? (
            <Check size={14} aria-hidden="true" />
          ) : (
            <Copy size={14} aria-hidden="true" />
          )}
          {status && (
            <span className={status === 'Copied' ? 'sr-only' : undefined} role="status">
              {status}
            </span>
          )}
        </button>
      </Tooltip>
    </div>
  );
}

const ReactionPicker = lazy(() => import('./emoji-picker'));
const analyticsReactions: Record<string, ReactionAnalytics['reaction']> = {
  '👍': 'thumbs_up',
  '❤️': 'heart',
  '😂': 'joy',
  '🎉': 'party',
  '😮': 'wow',
  '🙏': 'pray',
  '👎': 'thumbs_down',
};
type ReactionAnalytics = AnalyticsProperties<'message_reaction_changed'>;
function QuoteBlock({ children }: { children?: React.ReactNode }) {
  return <span> {children} </span>;
}

type HtmlPlugin = typeof rehypeRaw;
let htmlPlugin: HtmlPlugin | undefined;
function useHtmlPlugin(needed: boolean) {
  const [, loaded] = useState(false);
  useEffect(() => {
    if (needed && !htmlPlugin)
      void import('rehype-raw').then((module) => {
        htmlPlugin = module.default;
        loaded(true);
      });
  }, [needed]);
  return needed ? htmlPlugin : undefined;
}

type MarkdownPlugins = NonNullable<Parameters<typeof Markdown>[0]['rehypePlugins']>;
const quoteRemarkPlugins = [remarkGfm];
const quoteRehypePlugins: NonNullable<Parameters<typeof Markdown>[0]['rehypePlugins']> = [
  rehypeMessageBreaks,
  [rehypeSanitize, messageSchema],
];
const quoteAllowedElements = [
  'p',
  'div',
  'blockquote',
  'pre',
  'li',
  'td',
  'th',
  'h1',
  'h2',
  'h3',
  'h4',
  'h5',
  'h6',
  'strong',
  'em',
  'del',
  'code',
  'u',
  'br',
  'img',
];
const QuoteImage = ({ alt }: { alt?: string }) => {
  useInterfaceLanguage();
  return <span>{alt || uiText('common.image')}</span>;
};
const quoteComponents = {
  p: QuoteBlock,
  div: QuoteBlock,
  blockquote: QuoteBlock,
  pre: QuoteBlock,
  li: QuoteBlock,
  td: QuoteBlock,
  th: QuoteBlock,
  h1: QuoteBlock,
  h2: QuoteBlock,
  h3: QuoteBlock,
  h4: QuoteBlock,
  h5: QuoteBlock,
  h6: QuoteBlock,
  img: QuoteImage,
};

export const MessageQuote = memo(function MessageQuote({
  message,
  composing = false,
}: {
  message: NonNullable<Message['replyTo']> & { from?: string };
  composing?: boolean;
}) {
  useInterfaceLanguage();
  const botId = useContext(ChatBot);
  const raw = useHtmlPlugin(message.text.includes('<'));
  return (
    <Tooltip content={uiText('message.go_to_original_message')}>
      <button
        type="button"
        className="message-reply-quote"
        onClick={() => focusMessage(message.id, botId)}
      >
        {!composing && <CornerUpLeft className="message-reply-icon" size={14} />}
        <strong>
          {composing ? uiText('common.replying_to') : ''}
          {message.role === 'assistant'
            ? (message.from ?? 'Nod')
            : composing
              ? 'yourself'
              : uiText('common.you_2')}
        </strong>
        <span
          className="message-excerpt"
          style={{ whiteSpace: message.isQuote ? 'pre-wrap' : 'normal' }}
        >
          {message.isQuote ? (
            message.text
          ) : (
            <Markdown
              remarkPlugins={quoteRemarkPlugins}
              rehypePlugins={raw ? [raw, ...quoteRehypePlugins] : quoteRehypePlugins}
              allowedElements={quoteAllowedElements}
              unwrapDisallowed
              components={quoteComponents}
            >
              {message.text || uiText('common.attachment')}
            </Markdown>
          )}
        </span>
      </button>
    </Tooltip>
  );
});

function mentionsSchedules(text: string, origin: string) {
  return /\]\(\s*\/tasks\s*\)/.test(text) || text.includes(`${origin}/tasks)`);
}

function openSchedule(schedule?: Schedule) {
  openWork('schedule', schedule?.id, schedule?.botId);
}

function ScheduleActions({ scheduleId }: { scheduleId?: string }) {
  useInterfaceLanguage();
  const schedules = usePageData<Schedule[]>(schedulesPath);
  const schedule = scheduleId ? schedules.data?.find((item) => item.id === scheduleId) : undefined;
  return (
    <div className="message-schedule">
      <button
        type="button"
        className="message-schedule-button"
        onClick={() => openSchedule(schedule)}
      >
        <CalendarClock size={16} aria-hidden="true" />
        {schedule ? uiText('common.see_schedule') : uiText('common.see_schedules')}
      </button>
    </div>
  );
}

const BotAvatar = lazy(() =>
  import('./bot-avatar').then((module) => ({ default: module.BotAvatar })),
);

function withMentions(text: string, message: Message, bots: Bot[]) {
  if (!message.mentions?.length) return text;
  const positions = new Map<number, number>();
  if (message.displayText && message.mentions.some((pin) => pin.displayOffset === undefined)) {
    const source = message.text.matchAll(/@/g);
    for (const match of text.matchAll(/\]\([^)]*\)|@/g)) {
      if (match[0] !== '@') continue;
      const next = source.next();
      if (next.done) break;
      positions.set(next.value.index, match.index);
    }
  }
  return message.mentions.reduceRight((value, pin) => {
    const start = pin.displayOffset ?? positions.get(pin.offset) ?? pin.offset;
    if (text[start] !== '@') return value;
    let end = start + 1;
    for (const char of pin.name) {
      if (text[end] === '\\' && text.startsWith(char, end + 1)) end++;
      if (!text.startsWith(char, end)) return value;
      end += char.length;
    }
    const bot = bots.find((b) => b.id === pin.botId);
    const label = (bot?.name ?? pin.name).replace(/([\\[\]*_`<>~&|])/g, '\\$1');
    const href = bot ? botPath(bot.id) : `#mention-${pin.botId}`;
    const prefix = value.slice(0, start);
    const bang = /(?:^|[^\\])(?:\\\\)*!$/.test(prefix);
    const slash = /(?:^|[^\\])(?:\\\\)*\\$/.test(prefix);
    const safePrefix = bang ? `${prefix.slice(0, -1)}\\!` : slash ? `${prefix}\\` : prefix;
    return `${safePrefix}[@${label}](${href})${value.slice(end)}`;
  }, text);
}

export const MessageText = memo(function MessageText({
  text,
  connectedAppIds,
  handoff,
  handoffPaused,
  handoffTurnId,
  scheduleId,
}: {
  text: string;
  connectedAppIds?: ReadonlySet<string>;
  handoff?: boolean;
  handoffPaused?: boolean;
  handoffTurnId?: string;
  scheduleId?: string;
}) {
  const [kept, setKept] = useState(false);
  const formatted = useRef(false);
  const origin = typeof window === 'undefined' ? 'http://localhost:4310' : window.location.origin;
  const controls = (
    <>
      {(scheduleId || mentionsSchedules(text, origin)) && (
        <ScheduleActions scheduleId={scheduleId} />
      )}
      {(handoff || kept) && handoffTurnId && (
        <Suspense fallback={null}>
          <BrowserHandoff
            key={handoffTurnId}
            turnId={handoffTurnId}
            paused={handoffPaused}
            onKeep={setKept}
          />
        </Suspense>
      )}
    </>
  );
  const plain = !formatted.current && isPlainParagraph(text);
  if (!plain) formatted.current = true;
  if (plain)
    return (
      <div className="message-text" dir={textDirection(text)}>
        <p dir={textDirection(text)}>{text.trimEnd()}</p>
        {controls}
      </div>
    );
  return (
    <FormattedMessage
      text={text}
      connectedAppIds={connectedAppIds}
      origin={origin}
      scheduleId={scheduleId}
    >
      {controls}
    </FormattedMessage>
  );
});

const messageRemarkPlugins = [remarkGfm, remarkLinkDestinations];
const messageRehypePlugins: NonNullable<Parameters<typeof Markdown>[0]['rehypePlugins']> = [
  rehypeMessageBreaks,
  rehypeLocalLinks,
  [rehypeSanitize, messageSchema],
  rehypeTextDirection,
  rehypeDropBlankMessage,
];

const MarkdownBlock = memo(function MarkdownBlock({
  text,
  raw,
  components,
}: {
  text: string;
  raw?: HtmlPlugin;
  components: Components;
}) {
  const rehype = useMemo<MarkdownPlugins>(
    () => (raw ? [raw, ...messageRehypePlugins] : messageRehypePlugins),
    [raw],
  );
  return (
    <Markdown remarkPlugins={messageRemarkPlugins} rehypePlugins={rehype} components={components}>
      {text}
    </Markdown>
  );
});

function FormattedMessage({
  text,
  connectedAppIds,
  origin,
  scheduleId,
  children,
}: {
  text: string;
  connectedAppIds?: ReadonlySet<string>;
  origin: string;
  scheduleId?: string;
  children: ReactNode;
}) {
  useInterfaceLanguage();
  const preview = useMessageLinkPreview();
  const telegramUrl = useTelegramChatUrl(text);
  const raw = useHtmlPlugin(text.includes('<'));
  const actions = messageSetupLinks(text, origin, raw);
  const actionHrefs = actions.map((action) => action.href).join('\n');
  const connected = (href: string) =>
    href.startsWith('/apps?connect=') &&
    Boolean(connectedAppIds?.has(href.slice('/apps?connect='.length)));
  const components = useMemo(
    (): Components => ({
      table: ({ node, ...props }) => (
        <CopyBlock table>
          <table {...props} tabIndex={0} />
        </CopyBlock>
      ),
      pre: ({ node, ...props }) => (
        <CopyBlock>
          <pre {...props} />
        </CopyBlock>
      ),
      a: ({ href, children, node }) => {
        if (href?.startsWith('#mention-')) return <span className="bot-mention">{children}</span>;
        if (href && botIdOf(href))
          return (
            <a className="bot-mention" href={href}>
              {children}
            </a>
          );
        const link = safeMessageLink(href ?? '', origin);
        if (!link) return <span>{children}</span>;
        if (href === telegramUrl) return <TelegramChatLink href={telegramUrl} />;
        const linkText = messageLinkText(node?.children ?? []);
        const setup = setupLink(link, linkText);
        if (setup && actionHrefs.split('\n').includes(setup.href)) {
          const phrase = linkText.trim().replace(/\s+/g, ' ');
          const bare = !phrase || phrase.includes(setup.href);
          if (!connected(setup.href) && (bare || phrase === setup.label)) return null;
          return <strong className="setup-phrase">{bare ? setup.label : children}</strong>;
        }
        if (link.kind === 'navigation' && link.href === '/tasks')
          return scheduleId ? null : <span>{children}</span>;
        const anchor = {
          target:
            link.kind === 'navigation' ||
            setup?.href.startsWith('/apps?connect=') ||
            link.href.startsWith('/e2e/connect/')
              ? undefined
              : '_blank',
          rel:
            setup?.setup === 'vault' && link.href.startsWith('/payments/')
              ? 'opener'
              : 'noopener noreferrer',
          referrerPolicy: 'no-referrer',
        } as const;
        const label = setup ? setup.label : children;
        return link.kind === 'external' && href ? (
          <MessageExternalLink preview={preview} href={href} {...anchor}>
            {label}
          </MessageExternalLink>
        ) : (
          <a href={link.href} {...anchor}>
            {label}
          </a>
        );
      },
      img: ({ src, alt }) =>
        src ? (
          <img src={src} alt={alt ?? ''} loading="lazy" />
        ) : (
          <span>{alt || uiText('common.image')}</span>
        ),
      input: ({ checked }) => (
        <input
          type="checkbox"
          className="message-task-checkbox"
          checked={checked ?? false}
          readOnly
          disabled
        />
      ),
    }),
    [preview.handle, preview.id, telegramUrl, scheduleId, origin, actionHrefs, connectedAppIds],
  );
  return (
    <>
      <div className="message-text" dir={textDirection(text)}>
        {markdownBlocks(text).map((block, index) => (
          <MarkdownBlock
            key={index}
            text={block}
            raw={block.includes('<') ? raw : undefined}
            components={components}
          />
        ))}
        {actions.length > 0 && (
          <Suspense fallback={<span aria-busy="true">…</span>}>
            <SetupActions actions={actions.filter((action) => !connected(action.href))} />
          </Suspense>
        )}
        {children}
      </div>
      <MessageLinkTooltip preview={preview} />
    </>
  );
}

type MessagePanel =
  | { kind: 'menu'; anchor?: PointAnchor; compact: boolean }
  | {
      kind: 'reactions';
      expanded: boolean;
      keyboard: boolean;
      fromMenu?: boolean;
      anchor?: PointAnchor;
    };
type PointAnchor = ReturnType<typeof pointAnchor>;

function pointAnchor(element: HTMLElement, point: { x: number; y: number }) {
  const start = element.getBoundingClientRect();
  const offset = { x: point.x - start.left, y: point.y - start.top };
  return {
    contextElement: element,
    getBoundingClientRect() {
      const box = element.getBoundingClientRect();
      const x = box.left + offset.x;
      const y = box.top + offset.y;
      return { x, y, left: x, top: y, right: x, bottom: y, width: 0, height: 0 };
    },
  };
}

export interface MessageWork {
  title: string;
  status: 'needs_you' | 'working' | 'idle';
  done?: boolean;
  live?: Activity;
  onOpen?(): void;
}

function WorkLabel({ work }: { work: MessageWork }) {
  useInterfaceLanguage();
  const content = (
    <>
      {work.status !== 'idle' ? (
        <TaskMark status={work.status} size={22} />
      ) : (
        work.done && <TaskMark status="done" size={22} />
      )}
      <span className="message-work-title">{work.title}</span>
      {work.status === 'working' && (
        <span className="message-work-step">
          <LiveLine item={work.live} history={false} />
        </span>
      )}
    </>
  );
  return work.onOpen ? (
    <Tooltip content={uiText('chat.go_to_task')}>
      <button
        type="button"
        className="message-work"
        data-status={work.status}
        onClick={work.onOpen}
      >
        {content}
      </button>
    </Tooltip>
  ) : (
    <div className="message-work" data-status={work.status}>
      {content}
    </div>
  );
}

export const MessageBubble = memo(function MessageBubble({
  message,
  pendingAudio,
  connectedAppIds,
  grouped = false,
  streaming = false,
  onReply,
  onRetry,
  modelRecovery,
  onAnswer,
  onDismiss,
  answersDisabled,
  onApprove,
  onStopTask,
  taskStopped,
  codeRequest,
  handoff,
  handoffPaused,
  work,
  task,
  replyFrom,
  speakerName = 'Nod',
  onChoose,
  chosenText,
  onPass,
}: {
  message: Message;
  onChoose?(text: string): Promise<boolean>;
  chosenText?: string;
  onPass?(): Promise<{ botId: string; alreadySent: boolean }>;
  work?: MessageWork;
  task?: ReactNode;
  replyFrom?: string;
  speakerName?: string;
  pendingAudio?: ImagePreview;
  connectedAppIds?: ReadonlySet<string>;
  grouped?: boolean;
  streaming?: boolean;
  onReply?(quote?: string): void;
  onRetry?(): void;
  modelRecovery?: ModelRecovery;
  onAnswer?: AnswerChoicesProps['onAnswer'];
  onDismiss?(): Promise<boolean>;
  answersDisabled?: boolean;
  onApprove?(approved: boolean, label: string): Promise<boolean | 'unavailable'>;
  onStopTask?(): Promise<void>;
  taskStopped?: boolean;
  codeRequest?: boolean;
  handoff?: boolean;
  handoffPaused?: boolean;
}) {
  useInterfaceLanguage();
  const dateFormat = useDateFormat();
  const chatBots = useContext(ChatBots);
  const presentations = usePresentations(Boolean(message.presentation));
  const speaker = chatBots.find((b) => b.id === message.speakerBotId);
  const speakerTone = speaker && parseClayAvatar(speaker.avatar)?.color;
  const run =
    message.role === 'assistant' && message.presentation?.type === 'schedule-run'
      ? message.presentation
      : null;
  const visibleText =
    (message.role === 'user' ? message.displayText : undefined) ??
    message.audioCaption ??
    message.text;
  const hasCardChoices = Boolean(
    message.role === 'assistant' &&
    !streaming &&
    message.answerChoices &&
    (message.presentation?.type === 'items' || message.presentation?.type === 'compare'),
  );
  const card =
    message.role !== 'assistant' || streaming
      ? null
      : message.approval && !message.approval.fields
        ? 'approval'
        : !message.answerChoices
          ? null
          : hasCardChoices
            ? null
            : message.answerChoicesPending
              ? onAnswer
                ? 'choices'
                : null
              : message.choiceAnswer
                ? 'answered'
                : null;
  const outsideCard =
    message.role === 'assistant' &&
    !streaming &&
    (message.presentation?.type === 'items' ||
      message.presentation?.type === 'schedule' ||
      message.presentation?.type === 'facts' ||
      message.presentation?.type === 'compare' ||
      message.presentation?.type === 'draft' ||
      message.presentation?.type === 'pass');
  const cardText = card ? splitQuestion(visibleText) : null;
  const shownText =
    message.role === 'assistant' && message.approval?.fields && message.approval.cardQuestion
      ? message.approval.cardQuestion
      : visibleText;
  const cardTitle = cardText && (
    <MessageText text={cardText.question} connectedAppIds={connectedAppIds} />
  );
  const canCopy = Boolean(
    visibleText.trim() ||
    (message.presentation &&
      presentations?.presentationSchema.safeParse(message.presentation).success),
  );
  const visibleReply =
    message.replyTo && !(message.role === 'assistant' && message.replyTo.role === 'assistant')
      ? message.replyTo
      : null;
  const hasBubbleText = Boolean(
    visibleReply ||
    cardText?.lead ||
    pendingAudio ||
    (message.role === 'user' && message.attachments.length > 0) ||
    card ||
    shownText ||
    (message.role === 'assistant' &&
      !streaming &&
      message.presentation &&
      !outsideCard &&
      message.presentation.type !== 'apps' &&
      message.presentation.type !== 'schedule-run') ||
    (message.role === 'assistant' &&
      message.attachments.some(
        (attachment) =>
          !message.presentation ||
          !presentations
            ?.presentationImages(message.presentation)
            .some((image) => image.artifactId === attachment.id),
      )),
  );
  const cardInRow = outsideCard && !hasBubbleText;
  const hasBubbleContent = hasBubbleText || cardInRow;
  const [error, setError] = useState('');
  const [picked, setPicked] = useState<number[]>([]);
  const [written, setWritten] = useState('');
  const [sending, setSending] = useState(false);
  const [gone, setGone] = useState(false);
  const pickOptions = hasCardChoices ? message.answerChoices?.options : undefined;
  const multiple = hasCardChoices && message.answerChoices?.multiple === true;
  const answeredIds = hasCardChoices ? message.choiceAnswer?.choiceIds : undefined;
  const openChoices =
    !pickOptions &&
    onChoose &&
    message.role === 'assistant' &&
    !streaming &&
    message.presentation &&
    presentations
      ? presentations.presentationChoices(message.presentation).map((choice, index) => ({
          ...choice,
          id: String(index),
        }))
      : [];
  const openChosen = openChoices.findIndex(
    (choice) => chosenText !== undefined && choiceAnswerText([choice]) === chosenText,
  );
  const openAnswered = chosenText !== undefined;
  const interactionClosed = Boolean(
    hasCardChoices &&
    message.interaction &&
    (message.interaction.status === 'expired' ||
      message.interaction.status === 'superseded' ||
      message.interaction.status === 'cancelled'),
  );
  const interactionSelected = hasCardChoices ? message.interaction?.selectedOptionIds : undefined;
  const effectiveAnsweredIds = answeredIds ?? interactionSelected;
  const pickChoices = openChoices.length ? openChoices : (pickOptions ?? []);
  const answered = openChoices.length
    ? openChosen >= 0
      ? [openChosen]
      : []
    : pickOptions && effectiveAnsweredIds
      ? pickOptions.flatMap((option, index) =>
          effectiveAnsweredIds.includes(option.id) ? [index] : [],
        )
      : [];
  const pickedChoices = picked.map((index) => pickChoices[index]!);
  const cardPickClosed =
    gone ||
    interactionClosed ||
    (!openChoices.length &&
      hasCardChoices &&
      !message.answerChoicesPending &&
      !message.choiceAnswer &&
      !sending);
  const cardPickSent =
    answered.length > 0 ||
    openAnswered ||
    (hasCardChoices &&
      (Boolean(message.choiceAnswer) ||
        message.interaction?.status === 'selected' ||
        message.interaction?.status === 'fulfilled'));
  const cardPick: CardPick | null =
    pickChoices.length && (!cardPickClosed || cardPickSent)
      ? {
          chosen: answered.length ? answered : picked,
          written,
          multiple,
          sent: cardPickSent,
          disabled: openChoices.length
            ? answersDisabled === true || sending || openAnswered
            : gone ||
              interactionClosed ||
              !message.answerChoicesPending ||
              !onAnswer ||
              answersDisabled === true ||
              sending,
          choose(index) {
            if (sending || openAnswered) return;
            setPicked((current) =>
              !multiple
                ? [index]
                : current.includes(index)
                  ? current.filter((value) => value !== index)
                  : [...current, index].sort((a, b) => a - b),
            );
            if (!multiple) setWritten('');
            setError('');
          },
          write(next) {
            if (sending || openAnswered) return;
            setWritten(next);
            if (!multiple && next.trim()) setPicked([]);
            setError('');
          },
          send(fallback) {
            if (sending || openAnswered || gone) return;
            const note = (written.trim() || fallback?.trim() || '').trim();
            const chosen = multiple || !note ? pickedChoices : [];
            if (!note && !chosen.length) return;
            const text = [choiceAnswerText(chosen), note].filter(Boolean).join('\n');
            const choiceIds = chosen.map((choice) => choice.id);
            const outcome = openChoices.length
              ? onChoose?.(text)
              : onAnswer?.(
                  text,
                  !choiceIds.length
                    ? { custom: true }
                    : note
                      ? { choiceIds, custom: true }
                      : { choiceIds },
                );
            if (!outcome) return;
            setSending(true);
            setError('');
            void outcome.then(
              (result) => {
                setSending(false);
                if (result === true) {
                  setWritten('');
                  if (!chosen.length) setPicked([]);
                } else if (result === 'unavailable') {
                  setGone(true);
                  setError(uiText('message.this_choice_is_no_longer'));
                } else if (result === false) {
                  setError(uiText('message.your_choice_could_not_be'));
                }
              },
              (cause) => {
                setSending(false);
                setError(errorMessage(cause));
              },
            );
          },
          skip() {
            if (sending || openAnswered || gone) return;
            if (!onDismiss) {
              setGone(true);
              setWritten('');
              setPicked([]);
              return;
            }
            setSending(true);
            setError('');
            void onDismiss().then(
              (ok) => {
                setSending(false);
                if (ok) {
                  setGone(true);
                  setWritten('');
                  setPicked([]);
                } else {
                  setError(uiText('message.could_not_dismiss_this_prompt'));
                }
              },
              (cause) => {
                setSending(false);
                setError(errorMessage(cause));
              },
            );
          },
        }
      : null;
  const [copied, setCopied] = useState(false);
  const [quote, setQuote] = useState('');
  const [quotePoint, setQuotePoint] = useState({ left: 0, top: 0 });
  const quoteButton = useRef<HTMLButtonElement>(null);
  function selectQuote() {
    const value = selectedText(articleElement.current).trim().slice(0, 4000);
    const range = window.getSelection()?.rangeCount ? window.getSelection()!.getRangeAt(0) : null;
    if (value && range && typeof range.getBoundingClientRect === 'function') {
      const box = range.getBoundingClientRect();
      setQuotePoint({
        left: Math.max(8, Math.min(box.left, window.innerWidth - 190)),
        top: Math.max(8, box.top - 40),
      });
    }
    setQuote(value);
  }
  useLayoutEffect(() => {
    const selection = window.getSelection();
    if (!quote || !quoteButton.current || !selection?.rangeCount) return;
    const box = selection.getRangeAt(0).getBoundingClientRect();
    const button = quoteButton.current.getBoundingClientRect();
    const top = box.top - button.height - 8;
    setQuotePoint({
      left: Math.max(8, Math.min(box.left, window.innerWidth - button.width - 8)),
      top: Math.max(
        8,
        Math.min(top >= 8 ? top : box.bottom + 8, window.innerHeight - button.height - 8),
      ),
    });
  }, [quote]);
  useEffect(() => {
    if (!quote) return;
    const clear = () => setQuote('');
    const selectionChanged = () => {
      if (selectedText(articleElement.current).trim().slice(0, 4000) !== quote) clear();
    };
    window.addEventListener('scroll', clear, true);
    window.addEventListener('resize', clear);
    document.addEventListener('selectionchange', selectionChanged);
    return () => {
      window.removeEventListener('scroll', clear, true);
      window.removeEventListener('resize', clear);
      document.removeEventListener('selectionchange', selectionChanged);
    };
  }, [quote]);
  const [reaction, setReaction] = useState(message.reaction ?? null);
  const [reacting, setReacting] = useState(false);
  const [selectedName, setSelectedName] = useState('');
  const [panel, setPanel] = useState<MessagePanel | null>(null);
  const articleElement = useRef<HTMLElement>(null);
  const messageBody = useRef<HTMLDivElement>(null);
  const menuTrigger = useRef<HTMLButtonElement>(null);
  const pickerTrigger = useRef<HTMLButtonElement>(null);
  const switchingPanel = useRef(false);
  const reactionFocus = useRef<HTMLElement | null>(null);
  const copyTimeout = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const hold = useRef<{
    timer: ReturnType<typeof setTimeout>;
    pointerId: number;
    x: number;
    y: number;
  } | null>(null);
  const canOpenMenu = !streaming && Boolean(onReply || canCopy || message.role === 'assistant');
  const holdListeners = useRef(false);
  const cancelHold = useCallback(() => {
    if (hold.current) clearTimeout(hold.current.timer);
    hold.current = null;
    if (!holdListeners.current) return;
    holdListeners.current = false;
    document.removeEventListener('scroll', cancelHold, true);
    document.removeEventListener('pointerup', cancelHold);
    document.removeEventListener('pointercancel', cancelHold);
    window.removeEventListener('blur', cancelHold);
  }, []);
  const attachHoldListeners = useCallback(() => {
    if (holdListeners.current) return;
    holdListeners.current = true;
    document.addEventListener('scroll', cancelHold, true);
    document.addEventListener('pointerup', cancelHold);
    document.addEventListener('pointercancel', cancelHold);
    window.addEventListener('blur', cancelHold);
  }, [cancelHold]);
  const [menuMounted, setMenuMounted] = useState(false);
  function openMenu(point?: { x: number; y: number }) {
    cancelHold();
    const body = messageBody.current;
    switchingPanel.current = false;
    setMenuMounted(true);
    setPanel({
      kind: 'menu',
      anchor: body && point ? pointAnchor(body, point) : undefined,
      compact:
        Boolean(body) &&
        getComputedStyle(body!).getPropertyValue('--compact-message-actions').trim() === '1',
    });
  }
  function openReactions(fromMenu: boolean, keyboard: boolean) {
    const body = messageBody.current;
    const menuBox = menu.popup.ref.current?.getBoundingClientRect();
    switchingPanel.current = fromMenu;
    reactionFocus.current = fromMenu ? menuTrigger.current : pickerTrigger.current;
    setPanel({
      kind: 'reactions',
      expanded: false,
      keyboard,
      fromMenu,
      anchor:
        fromMenu && body && menuBox
          ? pointAnchor(body, { x: menuBox.left, y: menuBox.top })
          : undefined,
    });
  }
  const menu = useActionMenu({
    open: panel?.kind === 'menu',
    onOpenChange(next) {
      if (!next) setPanel((current) => (current?.kind === 'menu' ? null : current));
    },
    control: () => menuTrigger.current,
    restoreFocus: () => !switchingPanel.current,
    onOpened: (popup) =>
      focusMenuItem(popup.querySelector<HTMLElement>('[role^="menuitem"]:not([data-disabled])')),
  });
  const agentReaction =
    message.role === 'user'
      ? reactionEmoji(message.reactions?.find((item) => item.actor === 'assistant')?.reaction ?? '')
      : '';
  const shownReaction = reaction || agentReaction;
  const mountedReaction = useRef(shownReaction);
  const [leaving, setLeaving] = useState(false);
  const reactionClass = `reaction-pin${shownReaction && shownReaction !== mountedReaction.current ? ' is-new' : ''}${leaving ? ' is-leaving' : ''}`;
  useEffect(() => {
    setSelectedName('');
    setReaction(
      message.reaction ??
        message.reactions?.find((item) => item.actor === 'user')?.reaction ??
        null,
    );
  }, [message.reaction, message.reactions]);
  useEffect(
    () => () => {
      clearTimeout(copyTimeout.current);
    },
    [],
  );
  useEffect(() => () => cancelHold(), [cancelHold]);
  async function leave(value: string, method: ReactionAnalytics['method']) {
    if (reacting || leaving) return;
    setLeaving(true);
    await react(
      value,
      method,
      reactionName(value),
      window.matchMedia('(prefers-reduced-motion: reduce)').matches ? 0 : 180,
    );
    setLeaving(false);
  }
  async function react(
    value: string,
    method: ReactionAnalytics['method'],
    name = reactionName(value),
    delay = 0,
  ) {
    if (reacting || message.role !== 'assistant' || streaming) return;
    const capture = analyticsForCurrentSession();
    const next = nextReaction(reaction, value);
    setReacting(true);
    setPanel(null);
    if (panel?.kind === 'reactions') reactionFocus.current?.focus({ preventScroll: true });
    setError('');
    try {
      if (delay) await new Promise((done) => setTimeout(done, delay));
      await post(`/api/messages/${message.id}/reaction`, { reaction: next });
      setReaction(next);
      setSelectedName(next ? name : '');
      capture('message_reaction_changed', {
        operation: !next ? 'remove' : reaction ? 'change' : 'add',
        reaction: analyticsReactions[reactionEmoji(next ?? value)] ?? 'other',
        method,
        role: message.role,
      });
    } catch (cause) {
      setError(errorMessage(cause));
    } finally {
      setReacting(false);
    }
  }
  async function copy(method: 'button' | 'context_menu', markdown = false) {
    if (!canCopy) return;
    const capture = analyticsForCurrentSession();
    setPanel(null);
    try {
      const visual = presentations?.presentationSchema.safeParse(message.presentation);
      const content = message.audioCaption ?? message.text;
      const text =
        visual?.success && presentations
          ? `${content}\n\n${presentations.presentationText(visual.data)}`
          : content;
      if (markdown) await navigator.clipboard.writeText(text);
      else
        await copyContent(
          text,
          visual?.success
            ? undefined
            : articleElement.current?.querySelector<HTMLElement>('.message-text'),
        );
      capture('message_action', { action: 'copy', role: message.role, method });
      setCopied(true);
      clearTimeout(copyTimeout.current);
      copyTimeout.current = setTimeout(() => setCopied(false), 2000);
    } catch {
      setError(uiText('message.the_message_could_not_be'));
    }
  }
  function reply(method: 'button' | 'context_menu') {
    captureAnalytics('message_action', { action: 'reply', role: message.role, method });
    setPanel(null);
    onReply?.(quote || undefined);
    setQuote('');
  }
  const modelFailure =
    !run && message.role === 'assistant' && message.streamId?.startsWith('model-failure:')
      ? describeModelFailure(message.text)
      : undefined;
  const unexpectedError =
    !run &&
    message.role === 'assistant' &&
    message.streamId?.startsWith('failure:') &&
    message.presentation?.type === 'bug-report'
      ? message.presentation
      : undefined;
  if (message.presentation && !presentations)
    return (
      <article
        data-message-id={message.id}
        className={`message message-${message.role}`}
        tabIndex={-1}
      >
        <div className="message-content">
          {presentations === null ? (
            <>
              {shownText && (
                <div className="message-text" dir="auto">
                  {shownText}
                </div>
              )}
              <Notice kind="error">{uiText('message.nod_could_not_load_the_2')}</Notice>
            </>
          ) : (
            <Loading />
          )}
        </div>
      </article>
    );
  return (
    <article
      ref={articleElement}
      className={`message message-${message.role}${grouped ? ' message-grouped' : ''}${panel ? ' message-panel-open' : ''}`}
      aria-label={
        streaming
          ? uiText('message.is_responding', { speakerName })
          : message.role === 'user'
            ? uiText('common.you_2')
            : (message.speakerName ?? speakerName)
      }
      data-message-id={streaming ? undefined : message.id}
      onMouseUp={selectQuote}
      onKeyUp={selectQuote}
      tabIndex={-1}
    >
      <div
        className={speakerTone ? 'message-content bot-tone' : 'message-content'}
        data-tone={speakerTone}
      >
        {message.speakerBotId &&
          (speaker ? (
            <a className="delegated-speaker" href={botPath(speaker.id)}>
              <Suspense fallback={null}>
                <BotAvatar name={speaker.name} avatar={speaker.avatar} size="sm" paused />
              </Suspense>
              {speaker.name}
            </a>
          ) : (
            <strong>{message.speakerName}</strong>
          ))}
        {work && <WorkLabel work={work} />}
        {run && (
          <Suspense fallback={null}>
            <ScheduleRunTrack run={run} />
          </Suspense>
        )}
        {modelFailure && (
          <ModelFailureCard
            failure={modelFailure}
            alternative={
              modelRecovery?.alternative ? undefined : modelFailureAlternative(message.text)
            }
            onRetry={modelRecovery?.tryAgain ?? (onRetry && !streaming ? onRetry : undefined)}
            onContinue={modelRecovery?.continueWork}
            useAlternative={modelRecovery?.alternative}
            retryDisabled={answersDisabled || modelRecovery?.disabled}
          />
        )}
        {unexpectedError && (
          <Suspense fallback={null}>
            <BugReportNotice
              draftId={unexpectedError.draftId}
              title={unexpectedError.title}
              summary={unexpectedError.summary}
              details={message.text}
            />
          </Suspense>
        )}
        <div
          className="message-row"
          hidden={
            run?.outcome === 'failed' ||
            (run && message.text === presentations?.scheduleRunText(run)) ||
            Boolean(modelFailure) ||
            Boolean(unexpectedError) ||
            !hasBubbleContent
          }
        >
          <div className={`message-bubble${!streaming && shownReaction ? ' has-reaction' : ''}`}>
            <div
              className="message-body"
              ref={messageBody}
              onPointerDown={(event) => {
                cancelHold();
                if (
                  !canOpenMenu ||
                  panel ||
                  !event.isPrimary ||
                  event.button !== 0 ||
                  !['touch', 'pen'].includes(event.pointerType) ||
                  selectedText(articleElement.current) ||
                  (event.target as HTMLElement).closest(
                    'a,button,audio,video,input,textarea,select,[contenteditable="true"],[role="button"],.message-presentation,.message-attachments',
                  )
                )
                  return;
                const point = { x: event.clientX, y: event.clientY };
                attachHoldListeners();
                hold.current = {
                  ...point,
                  pointerId: event.pointerId,
                  timer: setTimeout(() => {
                    if (!selectedText(articleElement.current)) openMenu(point);
                    cancelHold();
                  }, 450),
                };
              }}
              onPointerMove={(event) => {
                const current = hold.current;
                if (
                  current &&
                  (current.pointerId !== event.pointerId ||
                    Math.hypot(event.clientX - current.x, event.clientY - current.y) > 10)
                )
                  cancelHold();
              }}
              onPointerLeave={cancelHold}
              onContextMenu={(event) => {
                if (
                  !canOpenMenu ||
                  selectedText(articleElement.current) ||
                  (event.target as HTMLElement).closest(
                    'a,button,audio,video,input,textarea,select,[contenteditable="true"],[role="button"],.message-presentation,.message-attachments',
                  )
                )
                  return;
                event.preventDefault();
                openMenu(
                  event.clientX || event.clientY
                    ? { x: event.clientX, y: event.clientY }
                    : undefined,
                );
              }}
            >
              {message.agent && (
                <MessageAgent name={message.agent} agentId={message.agentId} bots={chatBots} />
              )}
              {visibleReply && <MessageQuote message={{ ...visibleReply, from: replyFrom }} />}
              {cardText?.lead && (
                <MessageText text={cardText.lead} connectedAppIds={connectedAppIds} />
              )}
              {pendingAudio && (
                <div className="message-attachments">
                  <AudioPlayer item={pendingAudio} />
                </div>
              )}
              {message.role === 'user' && message.attachments.length > 0 && (
                <MessageAttachments attachments={message.attachments} />
              )}
              {card === 'approval' ? (
                <ApprovalChoiceCard
                  approval={message.approval!}
                  disabled={answersDisabled}
                  onAnswer={onApprove}
                  onStopTask={onStopTask}
                  taskStopped={taskStopped}
                >
                  {cardTitle}
                </ApprovalChoiceCard>
              ) : card === 'choices' ? (
                <AnswerChoices
                  key={message.id}
                  choices={message.answerChoices!}
                  question={message}
                  title={cardTitle}
                  disabled={answersDisabled}
                  onAnswer={onAnswer!}
                  onDismiss={onDismiss}
                />
              ) : card === 'answered' ? (
                <ChoiceAnswer
                  choices={message.answerChoices!}
                  answer={message.choiceAnswer!}
                  title={cardTitle}
                />
              ) : (
                shownText && (
                  <MessageText
                    text={withMentions(shownText, message, chatBots)}
                    connectedAppIds={connectedAppIds}
                    handoff={!streaming && handoff}
                    handoffPaused={handoffPaused}
                    handoffTurnId={message.turnId ?? undefined}
                    scheduleId={streaming ? undefined : message.scheduleId}
                  />
                )
              )}
              {message.role === 'assistant' &&
                !streaming &&
                message.presentation &&
                presentations &&
                (!outsideCard || cardInRow) &&
                message.presentation.type !== 'apps' &&
                message.presentation.type !== 'schedule-run' &&
                !unexpectedError &&
                (message.presentation.type === 'bug-report' ? (
                  <Suspense fallback={null}>
                    <BugReportCard
                      key={message.presentation.draftId}
                      draftId={message.presentation.draftId}
                      title={message.presentation.title}
                      summary={message.presentation.summary}
                    />
                  </Suspense>
                ) : (
                  <CardPickContext.Provider value={cardPick}>
                    <presentations.MessagePresentation
                      value={message.presentation}
                      messageId={message.id}
                      preferList={hasCardChoices}
                      passed={message.passed}
                      passDisabled={answersDisabled}
                      onPass={onPass}
                    />
                  </CardPickContext.Provider>
                ))}
              {message.role === 'assistant' && message.attachments.length > 0 && (
                <MessageAttachments
                  attachments={message.attachments.filter(
                    (attachment) =>
                      !message.presentation ||
                      !presentations
                        ?.presentationImages(message.presentation)
                        .some((image) => image.artifactId === attachment.id),
                  )}
                />
              )}
            </div>
            {!streaming && (
              <TooltipGroup>
                {canOpenMenu && (
                  <TooltipTrigger content={uiText('message.more_message_actions')}>
                    <button
                      ref={menuTrigger}
                      type="button"
                      className="message-trigger message-menu-trigger"
                      aria-label={uiText('message.more_message_actions')}
                      aria-haspopup="menu"
                      aria-expanded={
                        panel?.kind === 'menu' ||
                        (panel?.kind === 'reactions' && panel.fromMenu === true)
                      }
                      onClick={() => openMenu()}
                      onKeyDown={(event) => {
                        if (
                          event.key === 'ContextMenu' ||
                          (event.shiftKey && event.key === 'F10')
                        ) {
                          event.preventDefault();
                          openMenu();
                        }
                      }}
                    >
                      <Ellipsis size={17} aria-hidden="true" />
                    </button>
                  </TooltipTrigger>
                )}
                <TooltipTrigger content={formatFullDateTime(message.createdAt, dateFormat)}>
                  <time className="message-time" dateTime={message.createdAt}>
                    {formatTime(message.createdAt, dateFormat)}
                    {message.via ? ` · ${message.via}` : ''}
                  </time>
                </TooltipTrigger>
                <div
                  className="message-actions"
                  role="group"
                  aria-label={uiText('common.message_actions')}
                >
                  {onReply && (
                    <TooltipTrigger content={uiText('common.reply')}>
                      <button
                        type="button"
                        className="message-trigger message-reply-trigger"
                        aria-label={uiText('message.reply_to_message')}
                        onClick={() => reply('button')}
                      >
                        <CornerUpLeft size={17} aria-hidden="true" />
                      </button>
                    </TooltipTrigger>
                  )}
                  {message.role === 'assistant' && (
                    <PopoverRoot
                      open={panel?.kind === 'reactions'}
                      onOpenChange={(next, details) => {
                        if (next)
                          openReactions(
                            false,
                            !(details.event instanceof MouseEvent) || details.event.detail === 0,
                          );
                        else {
                          if (details.reason === 'outside-press' || details.reason === 'focus-out')
                            reactionFocus.current = null;
                          setPanel(null);
                        }
                      }}
                    >
                      <TooltipTrigger content={uiText('common.react')}>
                        <Popover.Trigger
                          render={
                            <button
                              type="button"
                              className="message-trigger message-react-trigger"
                              ref={pickerTrigger}
                              aria-label={uiText('message.react_to_message')}
                              disabled={reacting}
                            />
                          }
                        >
                          <SmilePlus size={17} aria-hidden="true" />
                        </Popover.Trigger>
                      </TooltipTrigger>
                      <Popover.Portal>
                        <PopoverPositioner
                          className="chat-emoji-positioner"
                          anchor={panel?.kind === 'reactions' ? panel.anchor : undefined}
                          align={panel?.kind === 'reactions' && panel.fromMenu ? 'start' : 'end'}
                          sideOffset={4}
                          collisionPadding={8}
                        >
                          <Popover.Popup
                            className={`chat-emoji-popover${panel?.kind === 'reactions' && panel.expanded ? '' : ' is-compact'}`}
                            aria-label={uiText('message.choose_a_reaction')}
                            finalFocus={() => reactionFocus.current ?? false}
                          >
                            <Suspense fallback={<Loading label={uiText('common.loading_emoji')} />}>
                              <ReactionPicker
                                expanded={panel?.kind === 'reactions' && panel.expanded}
                                keyboard={panel?.kind === 'reactions' && panel.keyboard}
                                selected={reaction}
                                onExpand={() =>
                                  setPanel((current) =>
                                    current?.kind === 'reactions'
                                      ? { ...current, expanded: true }
                                      : current,
                                  )
                                }
                                onSelect={(emoji, name) =>
                                  void react(
                                    emoji,
                                    panel?.kind === 'reactions' && panel.expanded
                                      ? 'picker'
                                      : 'quick',
                                    name,
                                  )
                                }
                              />
                            </Suspense>
                          </Popover.Popup>
                        </PopoverPositioner>
                      </Popover.Portal>
                    </PopoverRoot>
                  )}
                  {canCopy && (
                    <TooltipTrigger
                      content={copied ? uiText('common.copied') : uiText('common.copy_message')}
                    >
                      <button
                        type="button"
                        className="message-trigger message-copy-trigger"
                        aria-label={
                          copied ? uiText('common.message_copied') : uiText('common.copy_message')
                        }
                        onClick={() => void copy('button')}
                      >
                        {copied ? (
                          <Check size={17} aria-hidden="true" />
                        ) : (
                          <Copy size={17} aria-hidden="true" />
                        )}
                      </button>
                    </TooltipTrigger>
                  )}
                </div>
                {reaction && message.role === 'assistant' ? (
                  <TooltipTrigger
                    content={uiText('message.your_reaction_click_to_remove', {
                      reaction: selectedName || reactionName(reaction),
                    })}
                    key={reaction}
                  >
                    <button
                      type="button"
                      className={reactionClass}
                      disabled={reacting}
                      onClick={() => void leave(reaction, 'pin')}
                      aria-label={uiText('message.remove_your_reaction', {
                        reaction: selectedName || reactionName(reaction),
                      })}
                    >
                      <span aria-hidden="true">{reactionEmoji(reaction)}</span>
                    </button>
                  </TooltipTrigger>
                ) : (
                  agentReaction && (
                    <TooltipTrigger
                      content={uiText('message.nod_reacted', {
                        agentReaction: reactionName(agentReaction),
                      })}
                      key={agentReaction}
                    >
                      <span
                        className={reactionClass}
                        role="img"
                        aria-label={uiText('message.nod_reacted', {
                          agentReaction: reactionName(agentReaction),
                        })}
                      >
                        {agentReaction}
                      </span>
                    </TooltipTrigger>
                  )
                )}
              </TooltipGroup>
            )}
          </div>
        </div>
        {onRetry && !streaming && !modelFailure && (
          <div className="message-retry">
            <Button
              type="button"
              variant="outline"
              size="sm"
              disabled={answersDisabled}
              onClick={onRetry}
            >
              {uiText('common.retry')}
            </Button>
          </div>
        )}
        {message.role === 'assistant' && !streaming && (message.receipt || message.plan) && (
          <ReceiptLine receipt={message.receipt} plan={message.plan} />
        )}
        {message.role === 'assistant' && !streaming && message.modelNote && (
          <ModelNoteLine note={message.modelNote} />
        )}
        {task && <div className="message-task">{task}</div>}
        {message.role === 'assistant' &&
          !streaming &&
          message.presentation &&
          presentations &&
          ((outsideCard && !cardInRow) || message.presentation.type === 'apps') && (
            <CardPickContext.Provider value={cardPick}>
              <presentations.MessagePresentation
                value={message.presentation}
                messageId={message.id}
                preferList={hasCardChoices}
                passed={message.passed}
                passDisabled={answersDisabled}
                onPass={onPass}
              />
            </CardPickContext.Provider>
          )}
        {message.role === 'assistant' && !streaming && message.approval?.fields && (
          <ApprovalCard approval={message.approval} disabled={answersDisabled} onAnswer={onApprove}>
            <ApprovalFields
              fields={message.approval.fields}
              body={message.approval.body}
              bodyCut={message.approval.bodyCut}
            />
          </ApprovalCard>
        )}
        {message.role === 'assistant' && !streaming && codeRequest && <CodeRequestCard />}
        {quote &&
          onReply &&
          createPortal(
            <Button
              ref={quoteButton}
              type="button"
              variant="outline"
              size="sm"
              className="selection-reply"
              style={{ position: 'fixed', ...quotePoint, zIndex: 60 }}
              onMouseDown={(event) => event.preventDefault()}
              onClick={() => reply('button')}
            >
              <CornerUpLeft size={14} aria-hidden="true" />
              {uiText('message.reply_to_selection')}
            </Button>,
            document.body,
          )}
        {error && <Notice>{error}</Notice>}
        {copied && (
          <span className="sr-only" role="status">
            {uiText('common.copied')}
          </span>
        )}
      </div>
      {canOpenMenu && menuMounted && (
        <Menu.Root {...menu.root}>
          <ActionMenuPopup
            menu={menu}
            label={uiText('common.message_actions')}
            className="chat-message-menu"
            anchor={(panel?.kind === 'menu' && panel.anchor) || menuTrigger}
            align="start"
            sideOffset={0}
          >
            {onReply && (
              <ActionMenuItem onClick={() => reply('context_menu')}>
                <CornerUpLeft size={16} aria-hidden="true" />
                {uiText('common.reply')}
              </ActionMenuItem>
            )}
            {message.role === 'assistant' && (
              <ActionMenuItem
                disabled={reacting}
                onClick={(event) => openReactions(true, event.detail === 0)}
              >
                <SmilePlus size={16} aria-hidden="true" />
                {uiText('common.react')}
              </ActionMenuItem>
            )}
            {canCopy && (
              <>
                <ActionMenuItem onClick={() => void copy('context_menu')}>
                  {copied ? (
                    <Check size={16} aria-hidden="true" />
                  ) : (
                    <Copy size={16} aria-hidden="true" />
                  )}
                  {uiText('common.copy')}
                </ActionMenuItem>
                {!(panel?.kind === 'menu' && panel.compact) && (
                  <ActionMenuItem onClick={() => void copy('context_menu', true)}>
                    <Copy size={16} aria-hidden="true" />
                    {uiText('common.copy_markdown')}
                  </ActionMenuItem>
                )}
              </>
            )}
          </ActionMenuPopup>
        </Menu.Root>
      )}
    </article>
  );
});
