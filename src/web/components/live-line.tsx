import { useEffect, useId, useRef, useState } from 'react';
import type { Activity } from '../../shared/contracts';
import { plainText } from '../../shared/plain-text';
import { chatList, chatText, useChatLanguage, type ChatLanguage } from '../lib/chat-language';
import { Check, ChevronDown } from './common-icons';

const isolate = (value: string) => `\u2068${value}\u2069`;

const quietMinutes = (since: string) => Math.floor((Date.now() - Date.parse(since)) / 60_000);

function useQuietMinutes(since: string, enabled: boolean) {
  const [minutes, setMinutes] = useState(() => quietMinutes(since));
  useEffect(() => {
    setMinutes(quietMinutes(since));
    if (!enabled) return;
    const timer = setInterval(() => setMinutes(quietMinutes(since)), 15_000);
    return () => clearInterval(timer);
  }, [since, enabled]);
  return enabled && minutes > 0 ? minutes : 0;
}

function useSeconds(since?: number) {
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    if (!since) return;
    const timer = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(timer);
  }, [since]);
  return since ? Math.floor((now - since) / 1000) : 0;
}

function useIdleWord(enabled: boolean, language: ChatLanguage) {
  const [order, setOrder] = useState(() => shuffled(chatList(language, 'live.idle')));
  useEffect(() => setOrder(shuffled(chatList(language, 'live.idle'))), [language]);
  const [index, setIndex] = useState(0);
  useEffect(() => {
    if (!enabled) return;
    const timer = setInterval(() => setIndex((current) => (current + 1) % order.length), 2500);
    return () => clearInterval(timer);
  }, [enabled, order]);
  return order[index % order.length] ?? '';
}

function shuffled(source: string[]) {
  const words = [...source];
  for (let index = words.length - 1; index > 0; index--) {
    const pick = Math.floor(Math.random() * (index + 1));
    [words[index], words[pick]] = [words[pick]!, words[index]!];
  }
  return words;
}

export function LiveLine({
  item,
  quiet = true,
  history = true,
  clipped = false,
  sentAt,
}: {
  sentAt?: number;
  item?: Activity;
  quiet?: boolean;
  history?: boolean;
  clipped?: boolean;
}) {
  const language = useChatLanguage();
  const labelId = useId();
  const label = useRef<HTMLSpanElement>(null);
  const step = item?.step?.trim();
  const site = item?.doing === 'tool' ? item.site : null;
  const minutes = useQuietMinutes(item?.quietSince ?? '', quiet && Boolean(item));
  const work =
    item?.doing === 'tool'
      ? item.tool
      : item?.doing === 'model' && minutes && item.model
        ? chatText(language, 'live.waiting_for', { model: isolate(item.model) })
        : undefined;
  const sent = item ? undefined : sentAt;
  const seconds = useSeconds(sent);
  const described =
    step ||
    (site && chatText(language, 'live.using', { site })) ||
    work ||
    (sent && chatText(language, 'live.sent'));
  const queued = item?.doing === 'queued';
  const word = useIdleWord(!described && !queued, language);
  const meta = [
    step ? site || work : null,
    minutes ? chatText(language, 'live.minutes', { count: minutes }) : null,
    sent ? chatText(language, 'live.seconds', { count: seconds }) : null,
  ]
    .filter(Boolean)
    .map((part) => isolate(String(part)))
    .join(' · ');
  useEffect(() => {
    if (label.current) label.current.title = described ? (label.current.textContent ?? '') : '';
  }, [described, meta]);
  const current = (
    <span className="live-line-current" id={labelId} role="status" ref={label} dir="auto">
      {described ? (
        plainText(described)
      ) : queued ? (
        chatText(language, 'live.working')
      ) : (
        <>
          <span className="sr-only">{chatText(language, 'live.working')}</span>
          <span aria-hidden="true">{word}</span>
        </>
      )}
      {meta && ` · ${meta}`}
    </span>
  );
  const recent = item?.recent ?? [];
  if (!history || !item || !(recent.length || (clipped && described))) return current;
  return (
    <details className="live-line" dir="auto" key={item.turnId}>
      <summary aria-labelledby={labelId}>
        {current}
        <ChevronDown size={14} aria-hidden="true" />
      </summary>
      {recent.length > 0 && (
        <ol aria-label={chatText(language, 'live.recent')}>
          {recent.map((entry) => (
            <li key={entry.id}>
              <Check size={12} aria-hidden="true" />
              <span>
                {plainText(entry.summary)}
                {entry.site && <span className="live-line-site"> · {entry.site}</span>}
              </span>
            </li>
          ))}
        </ol>
      )}
    </details>
  );
}
