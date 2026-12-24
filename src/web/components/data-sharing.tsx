import type { ReactNode } from 'react';
import { docsPageUrl } from '../../shared/app-links';
import {
  ArrowUpRight,
  ChartColumn,
  Globe2,
  LockKeyhole,
  MessageSquareText,
  type IconComponent,
} from './icons';
import {
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  DialogDescription,
  DialogTitle,
  DialogTrigger,
} from './ui';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

const detailsUrl = docsPageUrl('trust/privacy.md');

function Item({
  icon: Icon,
  title,
  state,
  children,
}: {
  icon: IconComponent;
  title: string;
  state?: string;
  children: ReactNode;
}) {
  return (
    <li>
      <Icon size={20} aria-hidden="true" />
      <div>
        <p className="data-sharing-title">
          <strong>{title}</strong>
          {state && <span>{state}</span>}
        </p>
        <p>{children}</p>
      </div>
    </li>
  );
}

const state = (on: boolean) => (on ? uiText('common.on') : uiText('common.off'));

export function DataSharing({
  usage,
  traces,
  className,
}: {
  usage?: boolean;
  traces?: boolean;
  className?: string;
}) {
  useInterfaceLanguage();
  return (
    <Dialog>
      <DialogTrigger render={<button type="button" className={className} />}>
        {uiText('settings.how_nod')}
      </DialogTrigger>
      <DialogContent className="data-sharing">
        <DialogTitle>{uiText('settings.how_nod')}</DialogTitle>
        <DialogDescription>{uiText('settings.connected')}</DialogDescription>
        <ul>
          {usage !== undefined && (
            <Item icon={ChartColumn} title={uiText('common.usage')} state={state(usage)}>
              {uiText('settings.this_3')}
            </Item>
          )}
          {traces !== undefined && (
            <Item icon={MessageSquareText} title={uiText('common.local')} state={state(traces)}>
              {uiText('settings.developer_2')}
            </Item>
          )}
          <Item icon={Globe2} title={uiText('settings.your')}>
            {uiText('settings.your_3')}
          </Item>
          <Item icon={LockKeyhole} title={uiText('settings.saved')}>
            {uiText('settings.encrypted')}
          </Item>
        </ul>
        <p>{uiText('settings.when')}</p>
        <div className="data-sharing-actions">
          <a href={detailsUrl} target="_blank" rel="noreferrer">
            {uiText('common.full')} <ArrowUpRight size={14} aria-hidden="true" />
          </a>
          <DialogClose render={<Button />}>{uiText('common.got_it')}</DialogClose>
        </div>
      </DialogContent>
    </Dialog>
  );
}
