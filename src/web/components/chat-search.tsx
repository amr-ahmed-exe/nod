import { plainText } from '../../shared/plain-text';
import {
  useEffect,
  useId,
  useRef,
  useState,
  type RefObject,
  type InputHTMLAttributes,
} from 'react';
import { Autocomplete } from '@base-ui/react/autocomplete';
import type { Message } from '../../shared/contracts';
import { api, errorMessage, requestAccountVersion } from '../lib/api';
import { analyticsForCurrentSession } from '../lib/analytics';
import { navigate, sidebarItems } from '../lib/navigation';
import { botPath, focusMessage } from '../lib/bots';
import { newBot } from './bots';
import { formatDateTime, useDateFormat } from '../lib/date-format';
import { useArtifactDrawer } from './artifact-context';
import { ownedArtifactUrl } from '../lib/attachment-url';
import { reuseFile } from './attachment-files';
import { Button, SearchField, Skeleton } from './ui';
import { ArrowUpRight } from './icons';
import type { SearchItems } from './chat-tools';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

function highlighted(text: string, query: string) {
  const terms = [...new Set(query.match(/[\p{L}\p{N}]+/gu) ?? [])]
    .filter((term) => term.toUpperCase() !== 'OR')
    .sort((a, b) => b.length - a.length);
  if (!terms.length) return text;
  return text
    .split(new RegExp(`(${terms.join('|')})`, 'giu'))
    .map((part, index) => (index % 2 ? <mark key={index}>{part}</mark> : part));
}

export default function ChatSearch({
  files,
  tasks = [],
  bots = [],
  botId,
  mode,
  opened,
  query,
  setQuery,
  input,
  field,
  onChoose,
}: SearchItems & {
  mode: 'find' | 'commands';
  opened: boolean;
  query: string;
  setQuery(value: string): void;
  input: RefObject<HTMLInputElement | null>;
  field: Pick<
    InputHTMLAttributes<HTMLInputElement>,
    'aria-label' | 'autoComplete' | 'spellCheck' | 'placeholder' | 'maxLength'
  >;
  onChoose(action: () => void): void;
}) {
  useInterfaceLanguage();
  const author = bots.find((bot) => bot.id === botId)?.name ?? 'Nod';
  const drawer = useArtifactDrawer();
  const dateFormat = useDateFormat();
  const [search, setSearch] = useState<{
    query: string;
    items: Array<Message & { snippet?: string }>;
    error: string;
    loading: boolean;
  }>({ query: '', items: [], error: '', loading: false });
  const [attempt, setAttempt] = useState(0);
  const id = useId();
  const trimmedQuery = query.trim();
  const currentSearch = search.query === trimmedQuery;
  const results = currentSearch ? search.items : [];
  const error = currentSearch ? search.error : '';
  const loading =
    opened && mode === 'find' && Boolean(trimmedQuery) && (!currentSearch || search.loading);
  const active = useRef(0);
  useEffect(() => {
    const version = ++active.current;
    if (!opened || mode !== 'find') return;
    if (!trimmedQuery) {
      setSearch({ query: '', items: [], error: '', loading: false });
      return;
    }
    const controller = new AbortController();
    setSearch({ query: trimmedQuery, items: [], error: '', loading: true });
    const timer = setTimeout(() => {
      void api<Array<Message & { snippet?: string }>>(
        `/api/messages/search?q=${encodeURIComponent(trimmedQuery)}${botId ? `&botId=${botId}` : ''}`,
        { signal: controller.signal },
      )
        .then((items) => {
          if (!controller.signal.aborted && active.current === version)
            setSearch({ query: trimmedQuery, items, error: '', loading: false });
        })
        .catch((cause) => {
          if (!controller.signal.aborted && active.current === version)
            setSearch({
              query: trimmedQuery,
              items: [],
              error: errorMessage(cause),
              loading: false,
            });
        });
    }, 200);
    return () => {
      clearTimeout(timer);
      controller.abort();
    };
  }, [opened, mode, trimmedQuery, attempt]);
  const selectedFile = files.find(
    (file) => file.id === drawer.selectedId && !file.presentation && ownedArtifactUrl(file.url),
  );
  const commands = [
    ...(selectedFile
      ? [
          {
            id: 'reuse',
            label: uiText('chat.use_selected_file_in_message'),
            action: (capture: ReturnType<typeof analyticsForCurrentSession>) =>
              reuseFile(selectedFile, 'commands', capture),
          },
        ]
      : []),
    {
      id: 'new-bot',
      label: uiText('common.new_nod'),
      action: newBot,
    },
    ...bots
      .filter((bot) => bot.id !== botId)
      .map((bot) => ({
        id: `bot:${bot.id}`,
        label: uiText('common.open_2', { name: bot.name }),
        action: () => navigate(botPath(bot.id)),
      })),
    ...sidebarItems.map((item) => ({
      id: item.path,
      label: uiText('chat.open_page', { page: item.label() }),
      action: () => navigate(item.path),
    })),
    ...files.map((file) => ({
      id: file.id,
      label: uiText('common.preview', { name: file.name }),
      action: () => drawer.open(file.id),
    })),
    ...tasks
      .filter((task) => task.messageId)
      .map((task) => ({
        id: task.id,
        label: uiText('chat.go_to', { title: task.title }),
        action: () => focusMessage(task.messageId!, botId),
      })),
  ]
    .filter((item) => item.label.toLocaleLowerCase().includes(query.toLocaleLowerCase()))
    .slice(0, 30);
  const entries =
    mode === 'find'
      ? results.map((message) => ({
          id: message.id,
          message,
          action: () =>
            window.dispatchEvent(
              new CustomEvent('nod:focus-message', {
                detail: { messageId: message.id, ...(botId ? { botId } : {}) },
              }),
            ),
        }))
      : commands;
  function choose(index: number) {
    const entry = entries[index];
    if (!entry) return;
    const account = requestAccountVersion();
    const capture = analyticsForCurrentSession();
    onChoose(() => {
      if (account === requestAccountVersion()) entry.action(capture);
    });
  }
  return (
    <>
      <Autocomplete.Root inline open={opened} filter={null} value={query} onValueChange={setQuery}>
        <Autocomplete.Input
          ref={input}
          render={
            <SearchField
              onClear={() => {
                setQuery('');
                input.current?.focus();
              }}
            />
          }
          {...field}
          aria-describedby={`${id}-keys`}
          onKeyDown={(event) => {
            if (
              event.key !== 'Enter' ||
              event.nativeEvent.isComposing ||
              event.altKey ||
              event.ctrlKey ||
              event.metaKey ||
              event.currentTarget.hasAttribute('aria-activedescendant')
            )
              return;
            event.preventDefault();
            event.preventBaseUIHandler();
            choose(0);
          }}
        />
        <div className="chat-tool-results" aria-busy={loading}>
          <Autocomplete.List
            aria-label={
              mode === 'find' ? uiText('common.search_results') : uiText('common.commands')
            }
          >
            {entries.map((entry, index) => {
              const message = 'message' in entry ? entry.message : undefined;
              let snippet = '';
              if (message) {
                const text = plainText(message.audioCaption ?? message.text);
                const match = text.toLocaleLowerCase().indexOf(trimmedQuery.toLocaleLowerCase());
                const start = Math.max(0, match - 60);
                snippet =
                  match < 0 && message.snippet
                    ? plainText(message.snippet)
                    : text
                      ? `${start > 0 ? '…' : ''}${text.slice(start, start + 220)}${text.length > start + 220 ? '…' : ''}`
                      : message.attachments.map((item) => item.name).join(', ') ||
                        uiText('common.audio_message');
              }
              return (
                <Autocomplete.Item
                  key={entry.id}
                  value={entry.id}
                  index={index}
                  nativeButton
                  render={<button type="button" />}
                  onClick={() => choose(index)}
                >
                  {message ? (
                    <>
                      <span className="chat-search-meta">
                        <strong>{message.role === 'user' ? uiText('common.you') : author}</strong>
                        <time dateTime={message.createdAt}>
                          {formatDateTime(message.createdAt, dateFormat)}
                        </time>
                        <ArrowUpRight size={14} aria-hidden="true" />
                      </span>
                      <span className="chat-search-excerpt">
                        {highlighted(snippet, trimmedQuery)}
                      </span>
                    </>
                  ) : 'label' in entry ? (
                    entry.label
                  ) : null}
                </Autocomplete.Item>
              );
            })}
          </Autocomplete.List>
          {loading ? (
            <div
              className="chat-search-loading"
              role="status"
              aria-label={uiText('common.searching_messages')}
            >
              {[0, 1, 2].map((item) => (
                <div className="chat-search-skeleton" key={item} aria-hidden="true">
                  <Skeleton style={{ width: '28%' }} />
                  <Skeleton style={{ width: '92%' }} />
                  <Skeleton style={{ width: '68%' }} />
                </div>
              ))}
            </div>
          ) : error ? (
            <div className="chat-search-state">
              <p role="alert">{error}</p>
              <Button variant="outline" size="sm" onClick={() => setAttempt((value) => value + 1)}>
                {uiText('common.try_again')}
              </Button>
            </div>
          ) : !entries.length ? (
            <div className="chat-search-state" role={trimmedQuery ? 'status' : undefined}>
              {mode === 'commands' ? (
                <p>{uiText('chat.no_commands_found')}</p>
              ) : trimmedQuery ? (
                <>
                  <strong>{uiText('chat.no_matching_messages')}</strong>
                  <p>{uiText('chat.try_another_word_or_phrase')}</p>
                </>
              ) : (
                <p>{uiText('chat.search_by_word_name_or')}</p>
              )}
            </div>
          ) : null}
        </div>
      </Autocomplete.Root>
      <footer className="chat-search-help">
        <span className="chat-search-count" role="status">
          {loading
            ? uiText('common.searching')
            : error
              ? ''
              : entries.length
                ? `${entries.length} ${mode === 'find' ? (entries.length === 1 ? 'message' : 'messages') : 'commands'}`
                : ''}
        </span>
        <span className="chat-search-keys" aria-hidden="true">
          <span>{uiText('chat.navigate')}</span>
          <span>{uiText('common.open_3')}</span>
        </span>
      </footer>
      <span id={`${id}-keys`} className="sr-only">
        {uiText('chat.use_up_and_down_arrows')}
      </span>
    </>
  );
}
