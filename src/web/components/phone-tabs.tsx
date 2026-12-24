import { useState } from 'react';
import { useOverlayHistory } from '../hooks/use-overlay-history';
import { chatListPath } from '../lib/navigation';
import { switchTab } from '../lib/phone-tabs';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';
import {
  Blocks,
  Bug,
  CalendarClock,
  Briefcase,
  Ellipsis,
  FileText,
  MessageCircle,
  Send,
  Settings,
  type IconComponent,
} from './common-icons';
import { Dialog, DialogContent, DialogTitle } from './ui';
import './phone-tabs.css';

const tabs = [
  { paths: [chatListPath], label: () => uiText('common.chats'), icon: MessageCircle },
  { paths: ['/artifacts', '/pages'], label: () => uiText('nav.artifacts'), icon: FileText },
  { paths: ['/apps'], label: () => uiText('nav.apps'), icon: Blocks },
] satisfies Array<{ paths: string[]; label(): string; icon: IconComponent }>;

const morePages = [
  { path: '/tasks', label: () => uiText('nav.scheduled'), icon: CalendarClock },
  { path: '/channels', label: () => uiText('nav.channels'), icon: Send },
  { path: '/jobs', label: () => uiText('nav.jobs'), icon: Briefcase },
];

export function PhoneTabs({
  path,
  onSettings,
  onFeedback,
}: {
  path: string;
  onSettings(): void;
  onFeedback(): void;
}) {
  useInterfaceLanguage();
  const [open, setOpen] = useState(false);
  const dismiss = useOverlayHistory(open, () => setOpen(false));
  const moreActive = morePages.some((page) => page.path === path);
  return (
    <nav className="phone-tabs" aria-label={uiText('phone.main')}>
      {tabs.map((tab) => {
        const active = tab.paths.includes(path);
        return (
          <a
            key={tab.paths[0]}
            href={tab.paths[0]}
            className="phone-tab"
            aria-current={active ? 'page' : undefined}
            onClick={(event) => {
              if (event.button || event.metaKey || event.ctrlKey || event.shiftKey) return;
              event.preventDefault();
              switchTab(tab.paths[0]!);
            }}
          >
            <tab.icon size={22} aria-hidden="true" />
            <span>{tab.label()}</span>
          </a>
        );
      })}
      <button
        type="button"
        className="phone-tab"
        aria-haspopup="dialog"
        aria-current={moreActive ? 'page' : undefined}
        onClick={() => setOpen(true)}
      >
        <Ellipsis size={22} aria-hidden="true" />
        <span>{uiText('phone.more')}</span>
      </button>
      <Dialog open={open} onOpenChange={(next) => !next && dismiss()}>
        <DialogContent className="phone-sheet" aria-describedby={undefined}>
          <DialogTitle className="sr-only">{uiText('phone.more')}</DialogTitle>
          <ul className="phone-sheet-list">
            {morePages.map((page) => (
              <li key={page.path}>
                <button
                  type="button"
                  className="phone-sheet-item"
                  onClick={() => dismiss(() => switchTab(page.path))}
                >
                  <page.icon size={20} aria-hidden="true" />
                  {page.label()}
                </button>
              </li>
            ))}
            <li>
              <button
                type="button"
                className="phone-sheet-item"
                onClick={() => dismiss(onSettings)}
              >
                <Settings size={20} aria-hidden="true" />
                {uiText('common.settings')}
              </button>
            </li>
            <li>
              <button
                type="button"
                className="phone-sheet-item"
                onClick={() => dismiss(onFeedback)}
              >
                <Bug size={20} aria-hidden="true" />
                {uiText('common.report')}
              </button>
            </li>
          </ul>
        </DialogContent>
      </Dialog>
    </nav>
  );
}
