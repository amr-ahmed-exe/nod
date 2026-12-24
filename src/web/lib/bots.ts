import { createContext } from 'react';
import type { Activity } from '../../shared/contracts';
import type { Bot } from '../../shared/bots';
import { plainText } from '../../shared/plain-text';
import { uiText } from './chat-language';
import { formatDayLabel, formatTime, isSameDay } from './date-format';

export type { Bot };

export const botPath = (id: string) => `/bot/${id}`;
export { botIdOf } from '../../shared/app-links';

const cursorKey = (ownerId: string) => `nod.bot-cursors.${ownerId}`;

export function readChatCursors(ownerId: string): Record<string, string> {
  try {
    const value = JSON.parse(window.localStorage.getItem(cursorKey(ownerId)) ?? '{}');
    return value && typeof value === 'object' ? (value as Record<string, string>) : {};
  } catch {
    return {};
  }
}

export function writeChatCursor(ownerId: string, chatId: string, at: string) {
  const cursors = readChatCursors(ownerId);
  if (cursors[chatId] && cursors[chatId] >= at) return cursors;
  const next = { ...cursors, [chatId]: at };
  try {
    window.localStorage.setItem(cursorKey(ownerId), JSON.stringify(next));
  } catch {}
  return next;
}

export function chatUnread(bot: Bot, cursors: Record<string, string>) {
  const latest = bot.latestReply?.at;
  return Boolean(latest && (!cursors[bot.id] || cursors[bot.id] < latest));
}

export function botActivity(activity: Activity[] | undefined, id: string) {
  return activity?.find((item) => item.botId === id);
}

export function botLine(bot: Bot) {
  if (bot.status === 'needs_you' && bot.question)
    return uiText('bots.needs', { question: plainText(bot.question) });
  const last = bot.lastMessage;
  if (!last) return bot.job || uiText('bots.no');
  return last.from === 'owner'
    ? uiText('common.you_3', { text: plainText(last.text) })
    : plainText(last.text);
}

export function chatTime(at: string) {
  return isSameDay(at, new Date()) ? formatTime(at) : formatDayLabel(at);
}

export const ChatBot = createContext<string | undefined>(undefined);

export function focusMessage(messageId: string, botId?: string) {
  window.dispatchEvent(
    new CustomEvent('nod:focus-message', { detail: { messageId, ...(botId ? { botId } : {}) } }),
  );
}

export const ChatBots = createContext<Bot[]>([]);

export function toast(text: string) {
  window.dispatchEvent(new CustomEvent('nod:toast', { detail: text }));
}

export const botsChanged = () => window.dispatchEvent(new Event('nod:bots-changed'));
