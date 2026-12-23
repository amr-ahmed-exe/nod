import { useRef } from 'react';
import type { ClayAvatarConfig } from '../../shared/clay-avatar';
import { analyticsForCurrentSession } from '../lib/analytics';
import { useClayAvailable } from '../lib/clay-avatar';
import { ClayAvatar } from './clay-avatar';
import { CalendarClock, MessageCircle, Users } from './icons';
import { Button, Dialog, DialogContent, DialogDescription, DialogTitle } from './ui';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

const avatars: ClayAvatarConfig[] = [
  { character: 'nod', color: 'pink' },
  { character: 'owl', color: 'mint' },
  { character: 'fox', color: 'tangerine' },
  { character: 'duck', color: 'butter' },
  { character: 'cat', color: 'iris' },
  { character: 'frog', color: 'leaf' },
];

const features = [
  {
    icon: MessageCircle,
    get title() {
      return uiText('bots.its_own');
    },
    get text() {
      return uiText('bots.give');
    },
  },
  {
    icon: CalendarClock,
    get title() {
      return uiText('bots.works_on');
    },
    get text() {
      return uiText('bots.it_runs');
    },
  },
  {
    icon: Users,
    get title() {
      return uiText('bots.one');
    },
    get text() {
      return uiText('bots.every');
    },
  },
];

function Parade() {
  const available = useClayAvailable();
  if (!available) return null;
  const row = (copy: number) =>
    avatars.map((config, index) => (
      <span key={`${copy}-${config.character}`} className="meet-nods-walker">
        <span style={{ animationDelay: `${index * 0.18}s` }}>
          <ClayAvatar config={config} animated={false} size={76} />
        </span>
        <i />
      </span>
    ));
  return (
    <div className="meet-nods-parade" aria-hidden="true">
      <div>
        {row(0)}
        {row(1)}
      </div>
    </div>
  );
}

export default function MeetNods({ onDone, onCreate }: { onDone(): void; onCreate(): void }) {
  useInterfaceLanguage();
  const answered = useRef(false);
  const answer = (choice: 'create' | 'later' | 'close') => {
    if (answered.current) return;
    answered.current = true;
    analyticsForCurrentSession()('bots_intro_answered', { choice });
    onDone();
    if (choice === 'create') onCreate();
  };
  return (
    <Dialog open onOpenChange={(open) => !open && answer('close')}>
      <DialogContent className="meet-nods">
        <Parade />
        <div className="meet-nods-body">
          <div className="meet-nods-head">
            <span className="meet-nods-new">{uiText('common.new')}</span>
            <DialogTitle>{uiText('bots.meet')}</DialogTitle>
            <DialogDescription>{uiText('bots.now')}</DialogDescription>
          </div>
          <ul className="meet-nods-features">
            {features.map(({ icon: Icon, title, text }) => (
              <li key={title}>
                <span>
                  <Icon size={18} aria-hidden="true" />
                </span>
                <div>
                  <b>{title}</b>
                  <p>{text}</p>
                </div>
              </li>
            ))}
          </ul>
          <div className="meet-nods-actions">
            <Button onClick={() => answer('create')}>{uiText('bots.create_a')}</Button>
            <Button variant="ghost" onClick={() => answer('later')}>
              {uiText('common.maybe')}
            </Button>
          </div>
          <p className="meet-nods-note">{uiText('bots.the')}</p>
        </div>
      </DialogContent>
    </Dialog>
  );
}
