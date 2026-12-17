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

const state = (on: boolean) => (on ? 'On' : 'Off');

export function DataSharing({
  usage,
  traces,
  className,
}: {
  usage?: boolean;
  traces?: boolean;
  className?: string;
}) {
  return (
    <Dialog>
      <DialogTrigger render={<button type="button" className={className} />}>
        How Nod uses your data
      </DialogTrigger>
      <DialogContent className="data-sharing">
        <DialogTitle>How Nod uses your data</DialogTitle>
        <DialogDescription>
          Connected services receive the data they need to do your work. Nod sends no usage data and
          no conversation traces anywhere.
        </DialogDescription>
        <ul>
          {usage !== undefined && (
            <Item icon={ChartColumn} title="Usage data" state={state(usage)}>
              This build sends no usage data. The switch changes nothing.
            </Item>
          )}
          {traces !== undefined && (
            <Item icon={MessageSquareText} title="Local traces" state={state(traces)}>
              Developer mode only. A trace keeps a turn&apos;s prompt, tool calls and reply in the
              local database for 14 days, after Nod removes known secrets. Names and addresses can
              remain. Traces never leave this computer.
            </Item>
          )}
          <Item icon={Globe2} title="Your models and connected apps">
            Your model services receive your conversation and what Nod reads. By default, managed
            app calls pass through n8n&apos;s connection service and Composio, including email
            content.
          </Item>
          <Item icon={LockKeyhole} title="Saved passwords and cards">
            Encrypted in Vault on your Nod computer or server. Nod fills secret values on websites
            for sign-ins and payments you allow. Tools that fill saved values do not return them to
            the model. Private content visible in screenshots can still reach your model services.
          </Item>
        </ul>
        <p>
          When Composio Zero Data Retention is on, it limits covered execution logs. Composio's own
          sign-in apps need a Composio Enterprise plan for this coverage. Composio still processes
          calls and keeps metadata. Tool search queries, files and trigger events have separate
          rules.
        </p>
        <div className="data-sharing-actions">
          <a href={detailsUrl} target="_blank" rel="noreferrer">
            Full details <ArrowUpRight size={14} aria-hidden="true" />
          </a>
          <DialogClose render={<Button />}>Got it</DialogClose>
        </div>
      </DialogContent>
    </Dialog>
  );
}
