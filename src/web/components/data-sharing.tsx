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
        {uiText('settings.how_nod_uses_your_data')}
      </DialogTrigger>
      <DialogContent className="data-sharing">
        <DialogTitle>{uiText('settings.how_nod_uses_your_data')}</DialogTitle>
        <DialogDescription>
          {uiText('settings.connected_services_receive_the_data')}
        </DialogDescription>
        <ul>
          {usage !== undefined && (
            <Item icon={ChartColumn} title={uiText('common.usage_data')} state={state(usage)}>
              {uiText('settings.this_build_sends_no_usage_2')}
            </Item>
          )}
          {traces !== undefined && (
            <Item
              icon={MessageSquareText}
              title={uiText('common.local_traces')}
              state={state(traces)}
            >
              {uiText('settings.developer_mode_only_a_trace')}
            </Item>
          )}
          <Item icon={Globe2} title={uiText('settings.your_models_and_connected_apps')}>
            {uiText('settings.your_model_services_receive_your')}
          </Item>
          <Item icon={LockKeyhole} title={uiText('settings.saved_passwords_and_cards')}>
            {uiText('settings.encrypted_in_vault_on_your')}
          </Item>
        </ul>
        <p>{uiText('settings.when_composio_zero_data_retention')}</p>
        <div className="data-sharing-actions">
          <a href={detailsUrl} target="_blank" rel="noreferrer">
            {uiText('common.full_details')} <ArrowUpRight size={14} aria-hidden="true" />
          </a>
          <DialogClose render={<Button />}>{uiText('common.got_it')}</DialogClose>
        </div>
      </DialogContent>
    </Dialog>
  );
}
