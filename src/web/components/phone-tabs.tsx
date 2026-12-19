import { useState } from 'react';
import { useOverlayHistory } from '../hooks/use-overlay-history';
import { chatListPath } from '../lib/navigation';
import { switchTab } from '../lib/phone-tabs';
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
  { paths: [chatListPath], label: 'Chats', icon: MessageCircle },
  { paths: ['/artifacts', '/pages'], label: 'Artifacts', icon: FileText },
  { paths: ['/apps'], label: 'Apps', icon: Blocks },
] satisfies Array<{ paths: string[]; label: string; icon: IconComponent }>;

const morePages = [
  { path: '/tasks', label: 'Scheduled', icon: CalendarClock },
  { path: '/channels', label: 'Channels', icon: Send },
  { path: '/jobs', label: 'Jobs', icon: Briefcase },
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
  const [open, setOpen] = useState(false);
  const dismiss = useOverlayHistory(open, () => setOpen(false));
  const moreActive = morePages.some((page) => page.path === path);
  return (
    <nav className="phone-tabs" aria-label="Main">
      {tabs.map((tab) => {
        const active = tab.paths.includes(path);
        return (
          <a
            key={tab.label}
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
            <span>{tab.label}</span>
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
        <span>More</span>
      </button>
      <Dialog open={open} onOpenChange={(next) => !next && dismiss()}>
        <DialogContent className="phone-sheet" aria-describedby={undefined}>
          <DialogTitle className="sr-only">More</DialogTitle>
          <ul className="phone-sheet-list">
            {morePages.map((page) => (
              <li key={page.path}>
                <button
                  type="button"
                  className="phone-sheet-item"
                  onClick={() => dismiss(() => switchTab(page.path))}
                >
                  <page.icon size={20} aria-hidden="true" />
                  {page.label}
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
                Settings
              </button>
            </li>
            <li>
              <button
                type="button"
                className="phone-sheet-item"
                onClick={() => dismiss(onFeedback)}
              >
                <Bug size={20} aria-hidden="true" />
                Report a bug
              </button>
            </li>
          </ul>
        </DialogContent>
      </Dialog>
    </nav>
  );
}
