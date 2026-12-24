import { useEffect, useId, useRef, useState } from 'react';
import { QRCodeSVG } from 'qrcode.react';
import { Collapsible } from '@base-ui/react/collapsible';
import {
  ArrowLeft,
  ArrowRight,
  Bot,
  CircleCheck,
  ExternalLink,
  Settings,
  Unlink,
  UserRound,
} from '../components/icons';
import { IntegrationCard } from '../components/integration-card';
import { TelegramLink, TelegramSetup } from '../components/telegram-setup';
import {
  WhatsAppSetup,
  whatsappSetupHeading,
  type WhatsAppSetupStep,
} from '../components/whatsapp-setup';
import type { ChannelProvider, ChannelSetupSummary } from '../../shared/contracts';
import { telegramState, useChannelSettings } from '../hooks/use-channel-settings';
import { channelSetupBody, telegramBotUrl } from '../lib/secondary-pages';
import { formatDateTime } from '../lib/date-format';
import { PageHeader } from '../components/page-title';
import { Checkbox } from '../components/check-controls';
import {
  AlertDialog,
  Button,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogTitle,
  DialogTrigger,
  Field,
  Input,
  Loading,
  Notice,
} from '../components/ui';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

const providers = [
  {
    id: 'telegram' as const,
    name: 'Telegram',
    get description() {
      return uiText('channels.telegram_about');
    },
  },
  {
    id: 'whatsapp' as const,
    name: 'WhatsApp',
    get description() {
      return uiText('channels.whatsapp_about');
    },
  },
];
const channelStatus = {
  get 'needs-setup'() {
    return uiText('channels.needs_setup');
  },
  get 'coming-soon'() {
    return uiText('channels.coming_soon');
  },
  get 'connection-failed'() {
    return uiText('channels.failed');
  },
  get connecting() {
    return uiText('channels.connecting');
  },
};
const whatsappSteps = () => [
  uiText('channels.step_before'),
  uiText('channels.step_numbers'),
  uiText('channels.step_verify'),
  uiText('channels.step_delivery'),
];

function ExternalLinkText({ href, children }: { href: string; children: React.ReactNode }) {
  return (
    <a className="channel-external-link" href={href} target="_blank" rel="noopener noreferrer">
      {children}
      <ExternalLink size={16} />
    </a>
  );
}

function TelegramChat({ url }: { url: string }) {
  useInterfaceLanguage();
  const id = useId();
  return (
    <Collapsible.Root className="channel-chat" render={<section aria-labelledby={`${id}-title`} />}>
      <h3 id={`${id}-title`}>{uiText('channels.from_telegram')}</h3>
      <div className="channel-chat-actions">
        <Button render={<a href={url} target="_blank" rel="noopener noreferrer" />}>
          {uiText('channels.open_here')}
          <ExternalLink size={16} aria-hidden="true" />
        </Button>
        <Collapsible.Trigger render={<Button variant="outline" />}>
          {uiText('channels.scan_phone')}
        </Collapsible.Trigger>
      </div>
      <Collapsible.Panel className="channel-chat-phone">
        <div className="channel-chat-qr" data-analytics-private>
          <QRCodeSVG
            value={url}
            size={160}
            marginSize={4}
            level="M"
            role="img"
            title={uiText('channels.scan_title')}
          />
        </div>
        <p>{uiText('channels.scan_hint')}</p>
      </Collapsible.Panel>
    </Collapsible.Root>
  );
}

function ChannelSetupStep({
  step,
  fields,
  onField,
  policy,
  onPolicy,
}: {
  step: number;
  fields: Record<string, string>;
  onField(name: string, value: string): void;
  policy: boolean;
  onPolicy(value: boolean): void;
}) {
  useInterfaceLanguage();
  const field = (name: string) => ({
    value: fields[name] ?? '',
    onChange: (event: React.ChangeEvent<HTMLInputElement>) => onField(name, event.target.value),
  });
  if (step === 0)
    return (
      <>
        <p>{uiText('channels.cloud_api_intro')}</p>
        <ul className="channel-requirements">
          <li>{uiText('channels.need_app')}</li>
          <li>{uiText('channels.need_number')}</li>
          <li>{uiText('channels.need_callback')}</li>
        </ul>
        <p>{uiText('channels.replies_window')}</p>
        <label className="channel-policy">
          <Checkbox checked={policy} required onCheckedChange={onPolicy} />
          <span>
            {uiText('channels.allowed_under')}{' '}
            <ExternalLinkText href="https://www.whatsapp.com/legal/business-solution-terms">
              {uiText('channels.current_terms')}
            </ExternalLinkText>
            .
          </span>
        </label>
      </>
    );
  if (step === 1)
    return (
      <>
        <Field label={uiText('channels.number_id')} hint={uiText('channels.number_id_hint')}>
          <Input
            inputMode="numeric"
            pattern="[0-9]+"
            required
            autoFocus
            {...field('phoneNumberId')}
          />
        </Field>
        <Field label={uiText('channels.your_number')} hint={uiText('channels.your_number_hint')}>
          <Input
            inputMode="tel"
            pattern="[0-9]{7,15}"
            placeholder="351910000000"
            required
            {...field('allowedNumber')}
          />
        </Field>
      </>
    );
  if (step === 2)
    return (
      <>
        <p>{uiText('channels.copy_from_meta')}</p>
        <Field label={uiText('channels.business_token')}>
          <Input type="password" autoComplete="off" required autoFocus {...field('accessToken')} />
        </Field>
        <Field label={uiText('channels.app_secret')}>
          <Input type="password" autoComplete="off" required {...field('appSecret')} />
        </Field>
      </>
    );
  return (
    <>
      <p>{uiText('channels.callback_note')}</p>
      <Field label={uiText('channels.public_callback')} hint={uiText('channels.callback_later')}>
        <Input
          type="url"
          pattern="https://.*"
          placeholder="https://your-domain.example/api/webhooks/whatsapp"
          autoFocus
          {...field('webhookUrl')}
        />
      </Field>
      <Field label={uiText('channels.verify_token')} hint={uiText('channels.verify_token_hint')}>
        <Input
          type="password"
          autoComplete="off"
          minLength={16}
          maxLength={256}
          pattern="[A-Za-z0-9_-]{16,256}"
          required
          {...field('verifyToken')}
        />
      </Field>
    </>
  );
}

function ChannelCard({
  provider,
  setup,
  configured,
  connected,
  busy,
  onConnect,
  onPair,
  onReconnect,
  available,
  error,
  lastMessageAt,
}: {
  provider: (typeof providers)[number];
  setup?: ChannelSetupSummary;
  configured: boolean;
  connected: boolean;
  busy: boolean;
  onConnect(): void;
  onPair(): void;
  onReconnect(): void;
  available?: boolean;
  error?: string;
  lastMessageAt?: string | null;
}) {
  useInterfaceLanguage();
  const comingSoon = 'comingSoon' in provider;
  const needsDelivery = Boolean(
    setup?.enabled &&
    (setup.webhookStatus === 'registration_pending' ||
      (setup.mode === 'webhook' && setup.webhookStatus !== 'registered')),
  );
  const needsPairing = Boolean(
    setup?.enabled &&
    ((provider.id === 'telegram' && !setup.allowedUserId) ||
      (setup.mode === 'linked' && setup.connectionState !== 'connected')),
  );
  const retrying =
    setup?.mode === 'linked' &&
    (setup.connectionState === 'connecting' || setup.connectionState === 'disconnected');
  const status: keyof typeof channelStatus | null = connected
    ? retrying
      ? 'connecting'
      : setup?.connectionState === 'awaiting_scan'
        ? 'needs-setup'
        : available === false
          ? 'connection-failed'
          : needsDelivery || needsPairing || !configured
            ? 'needs-setup'
            : null
    : comingSoon
      ? 'coming-soon'
      : null;
  const reconnect = setup?.enabled ? (
    <Button
      variant="outline"
      size="sm"
      aria-label={uiText('channels.reconnect_name', { name: provider.name })}
      disabled={busy}
      onClick={onReconnect}
    >
      {uiText('common.reconnect')}
    </Button>
  ) : null;
  return (
    <IntegrationCard
      id={`channel-${provider.id}`}
      className="channel-option"
      name={provider.name}
      logo={<img src={`/logos/${provider.id}.svg`} alt="" width={24} height={24} />}
      description={provider.description}
      detail={
        [
          setup?.managed ? uiText('channels.server_managed') : '',
          error ||
            (connected && !needsDelivery && !needsPairing && lastMessageAt !== undefined
              ? lastMessageAt
                ? uiText('channels.last_message', { value1: formatDateTime(lastMessageAt) })
                : uiText('channels.no_message')
              : ''),
        ]
          .filter(Boolean)
          .join(' ') || undefined
      }
      badge={
        status && (
          <span className="channel-chip" data-status={status}>
            {channelStatus[status]}
          </span>
        )
      }
      actions={
        setup?.managed ? (
          reconnect
        ) : connected ? (
          <div className="channel-account-actions">
            {reconnect}
            {provider.id === 'telegram' && (needsDelivery || needsPairing) ? (
              <Button variant="outline" size="sm" disabled={busy} onClick={onPair}>
                {needsDelivery
                  ? uiText('channels.retry_connection')
                  : uiText('channels.finish_setup')}
                <ArrowRight size={16} />
              </Button>
            ) : needsDelivery ? (
              <Dialog>
                <DialogTrigger render={<Button variant="outline" size="sm" disabled={busy} />}>
                  {uiText('channels.finish_setup')}
                  <ArrowRight size={16} />
                </DialogTrigger>
                <DialogContent>
                  <DialogTitle>
                    {uiText('channels.finish_name', { name: provider.name })}
                  </DialogTitle>
                  <DialogDescription>
                    {setup?.webhookStatus === 'registration_pending'
                      ? uiText('channels.restart_to_retry')
                      : uiText('channels.finish_callback')}
                  </DialogDescription>
                  {setup?.webhookUrl && (
                    <div className="channel-delivery-address">
                      <span>{uiText('channels.callback_url')}</span>
                      <code>{setup.webhookUrl}</code>
                    </div>
                  )}
                  {setup?.webhookStatus !== 'registration_pending' && (
                    <p>{uiText('channels.use_saved_token')}</p>
                  )}
                </DialogContent>
              </Dialog>
            ) : null}
            <Button
              variant="ghost"
              size="icon"
              data-manage-channel={provider.id}
              title={uiText('channels.manage', { name: provider.name })}
              aria-label={uiText('channels.manage', { name: provider.name })}
              disabled={busy}
              onClick={onConnect}
            >
              <Settings size={16} aria-hidden="true" />
            </Button>
          </div>
        ) : (
          !comingSoon && (
            <Button
              variant="outline"
              size="sm"
              className="channel-connect"
              aria-label={uiText('common.connect', { name: provider.name })}
              data-connect-channel={provider.id}
              disabled={busy}
              onClick={onConnect}
            >
              {uiText('common.connect_2')}
            </Button>
          )
        )
      }
    />
  );
}

export function Channels() {
  useInterfaceLanguage();
  const [editing, setEditing] = useState<ChannelProvider | null>(null);
  const {
    data,
    settings,
    error,
    setError,
    loadError,
    loading,
    busy,
    pairingUrl,
    setPairingUrl,
    load,
    save,
    pairingLink,
    remove,
    reconnect,
  } = useChannelSettings({
    watchTelegram: editing === 'telegram',
    watchWhatsApp: editing === 'whatsapp',
  });
  const [step, setStep] = useState(0);
  const [fields, setFields] = useState<Record<string, string>>({});
  const whatsappCloud = fields.connection === 'cloud';
  const [policy, setPolicy] = useState(false);
  const [resuming, setResuming] = useState(false);
  const [whatsappStep, setWhatsappStep] = useState<WhatsAppSetupStep>('start');
  const [removing, setRemoving] = useState<ChannelProvider | null>(null);
  const [removeError, setRemoveError] = useState('');
  const page = useRef<HTMLDivElement>(null);
  const removeTrigger = useRef<HTMLButtonElement | null>(null);
  const setupTrigger = useRef<HTMLButtonElement | null>(null);
  const manageTitle = useRef<HTMLHeadingElement>(null);
  const returnToDisconnect = useRef(false);
  const removeProvider = useRef<ChannelProvider | null>(null);
  const channels = providers.map((provider) => {
    const setup = settings?.channels.find((item) => item.provider === provider.id);
    const live = data?.channels.find((item) => item.provider === provider.id);
    const configured = Boolean(
      data?.channels.some((item) => item.provider === provider.id && item.status === 'configured'),
    );
    return {
      provider,
      setup,
      configured,
      connected: Boolean(setup?.enabled || configured),
      available: live?.available,
      error: live?.error,
      lastMessageAt: live?.lastMessageAt,
    };
  });
  const telegramSetup = channels[0].setup;
  const telegramStatus = telegramState(telegramSetup);
  const telegramUrl = telegramBotUrl(telegramSetup?.accountHandle);
  const telegramWaiting = editing === 'telegram' && telegramStatus.waiting;
  const telegramStage =
    editing !== 'telegram'
      ? ''
      : [
          telegramSetup?.enabled,
          telegramSetup?.webhookStatus,
          telegramSetup?.allowedUserId,
          telegramWaiting,
          pairingUrl,
        ].join(':');
  useEffect(() => {
    if (telegramStage)
      document
        .querySelector<HTMLElement>('[role="dialog"] [data-telegram-primary]')
        ?.focus({ preventScroll: true });
  }, [telegramStage]);
  function close() {
    returnToDisconnect.current = false;
    setEditing(null);
    setFields({});
    setPolicy(false);
    setStep(0);
    setError('');
    setPairingUrl(null);
  }
  useEffect(() => {
    if (!settings?.ready) return;
    const openRequested = () => {
      const url = new URL(window.location.href);
      if (!url.searchParams.has('connect')) return;
      const requested = providers.find(({ id }) => id === url.searchParams.get('connect'))?.id;
      url.searchParams.delete('connect');
      window.history.replaceState(
        window.history.state,
        '',
        `${url.pathname}${url.search}${url.hash}`,
      );
      if (requested) open(requested);
    };
    openRequested();
    window.addEventListener('popstate', openRequested);
    return () => window.removeEventListener('popstate', openRequested);
  }, [settings?.ready]);
  function open(provider: ChannelProvider) {
    setupTrigger.current =
      document.activeElement instanceof HTMLButtonElement ? document.activeElement : null;
    setFields({});
    setPolicy(false);
    setError('');
    setStep(0);
    setEditing(provider);
  }
  async function submit(event: React.FormEvent) {
    event.preventDefault();
    if (!editing || busy || !settings?.ready) return;
    if (editing === 'whatsapp' && whatsappCloud && step < whatsappSteps().length - 1) {
      setStep((value) => value + 1);
      return;
    }
    const provider = editing;
    const result = await save(provider, channelSetupBody(provider, fields, policy));
    if (provider === 'telegram') {
      if (result.ok && telegramState(result.channel).paired) close();
      else if (result.ok || result.channel?.enabled) setFields({});
    } else if (result.ok) close();
  }
  async function newTelegramLink() {
    if (busy || !settings?.ready) return;
    if (!(await pairingLink('telegram'))) return;
    setFields({});
    setEditing('telegram');
  }
  async function resumeTelegram() {
    if (busy || resuming) return;
    setupTrigger.current =
      document.activeElement instanceof HTMLButtonElement ? document.activeElement : null;
    setError('');
    setEditing('telegram');
    setResuming(true);
    try {
      const latest = await load();
      if (!latest?.ready) return;
      const state = telegramState(
        latest.channels.find((channel) => channel.provider === 'telegram'),
      );
      if (state.saved && !state.paired && !state.waiting) await newTelegramLink();
    } finally {
      setResuming(false);
    }
  }
  async function disconnect() {
    const provider = removing;
    if (!provider || busy) return;
    setRemoveError('');
    const failure = await remove(provider);
    if (failure === '') {
      setRemoving(null);
      close();
    } else if (failure) setRemoveError(failure);
  }
  function confirmDisconnect(provider: ChannelProvider) {
    removeTrigger.current =
      document.activeElement instanceof HTMLButtonElement ? document.activeElement : null;
    removeProvider.current = provider;
    returnToDisconnect.current = true;
    setRemoveError('');
    setRemoving(provider);
  }
  const selected = channels.find((channel) => channel.provider.id === editing);
  const managing = Boolean(
    selected?.setup?.enabled &&
    !whatsappCloud &&
    (editing === 'telegram' ? telegramStatus.paired : selected.setup.mode !== 'linked'),
  );
  function cards(items: typeof channels) {
    return (
      <div className="channel-options">
        {items.map((channel) => (
          <ChannelCard
            key={channel.provider.id}
            {...channel}
            busy={busy || resuming || (!settings?.ready && !channel.setup?.managed)}
            onConnect={() => open(channel.provider.id)}
            onPair={() =>
              channel.provider.id === 'whatsapp' ? open('whatsapp') : void resumeTelegram()
            }
            onReconnect={async () => {
              if ((await reconnect(channel.provider.id)) && channel.setup?.mode === 'linked')
                open('whatsapp');
            }}
          />
        ))}
      </div>
    );
  }
  return (
    <div className="channels-route">
      <PageHeader path="/channels" large />
      <div className="content-page secondary-page channels-page" ref={page}>
        <p className="channel-runtime-note">{uiText('channels.keep_running')}</p>
        {(error || loadError) && !editing && <Notice>{error || loadError}</Notice>}
        {loadError && !editing && (
          <Button
            variant="outline"
            size="sm"
            disabled={loading || busy}
            onClick={() => void load()}
          >
            {loading ? uiText('channels.retrying') : uiText('channels.retry_loading')}
          </Button>
        )}
        {data?.error && !data.channels.some((channel) => channel.error === data.error) && (
          <Notice>{data.error}</Notice>
        )}
        {settings && !settings.ready && <Notice>{uiText('channels.needs_key_store')}</Notice>}
        {!data || !settings ? (
          loading ? (
            <Loading label={uiText('channels.checking')} />
          ) : null
        ) : (
          cards(channels)
        )}
        <AlertDialog
          open={Boolean(removing)}
          onOpenChange={(value) => {
            if (!value && !busy) setRemoving(null);
          }}
          onOpenChangeComplete={(open) => {
            if (open || editing) return;
            const trigger = removeTrigger.current;
            if (trigger?.isConnected) trigger.focus({ preventScroll: true });
            else
              (
                document.querySelector<HTMLButtonElement>('[data-channel-disconnect]') ??
                page.current?.querySelector<HTMLButtonElement>(
                  `[data-connect-channel="${removeProvider.current}"]`,
                ) ??
                document.querySelector<HTMLElement>('#workspace')
              )?.focus({ preventScroll: true });
          }}
        >
          <DialogContent
            className="channel-remove-dialog"
            aria-busy={busy}
            initialFocus={() => document.querySelector<HTMLButtonElement>('[data-keep-channel]')}
            finalFocus={false}
          >
            <DialogTitle>
              {uiText('channels.disconnect_title', {
                name: removing === 'whatsapp' ? 'WhatsApp' : 'Telegram',
              })}
            </DialogTitle>
            <DialogDescription>{uiText('channels.stop_receiving')}</DialogDescription>
            {removeError && <Notice>{removeError}</Notice>}
            <div className="channel-remove-actions">
              <Button
                data-keep-channel
                variant="outline"
                disabled={busy}
                onClick={() => setRemoving(null)}
              >
                {uiText('channels.keep_connected')}
              </Button>
              <Button variant="destructive" disabled={busy} onClick={() => void disconnect()}>
                {busy ? uiText('channels.disconnecting') : uiText('common.disconnect')}
              </Button>
            </div>
          </DialogContent>
        </AlertDialog>
        <Dialog
          open={Boolean(editing) && !removing}
          onOpenChange={(value) => {
            if (!value && !busy && !resuming) close();
          }}
          onOpenChangeComplete={(open) => {
            if (open || removing) return;
            const trigger = setupTrigger.current;
            if (trigger?.isConnected) trigger.focus({ preventScroll: true });
            else
              (
                page.current?.querySelector<HTMLElement>(
                  '[data-manage-channel], [data-connect-channel]',
                ) ?? document.querySelector<HTMLElement>('#workspace')
              )?.focus({ preventScroll: true });
          }}
        >
          <DialogContent
            className={
              managing ? 'channel-wizard app-manage-dialog channel-manage-dialog' : 'channel-wizard'
            }
            initialFocus={() => {
              const back = returnToDisconnect.current;
              returnToDisconnect.current = false;
              const disconnect = back
                ? document.querySelector<HTMLButtonElement>('[data-channel-disconnect]')
                : null;
              return disconnect ?? (managing ? manageTitle.current : true);
            }}
            finalFocus={false}
          >
            {managing ? (
              <>
                <div className="dialog-heading app-manage-heading">
                  <img src={`/logos/${editing}.svg`} alt="" width={28} height={28} />
                  <DialogTitle ref={manageTitle} tabIndex={-1}>
                    {selected?.provider.name}
                  </DialogTitle>
                </div>
                <div className="compact-account" data-analytics-private>
                  <span className="app-account-avatar" aria-hidden="true">
                    {editing === 'telegram' ? <Bot size={18} /> : <UserRound size={18} />}
                  </span>
                  <div className="compact-account-details">
                    <span className="compact-account-name">
                      {selected?.setup?.accountName ||
                        selected?.setup?.accountHandle ||
                        uiText('channels.your_account')}
                    </span>
                    {selected?.setup?.accountName && selected.setup.accountHandle && (
                      <span className="compact-account-email">{selected.setup.accountHandle}</span>
                    )}
                    <span className="app-account-status">
                      <CircleCheck size={12} aria-hidden="true" />
                      {uiText('common.connected_2')}
                    </span>
                  </div>
                  <div className="app-account-actions">
                    <Button
                      variant="ghost"
                      size="icon"
                      className="account-disconnect"
                      data-channel-disconnect
                      aria-label={uiText('channels.disconnect_name', {
                        name: selected?.provider.name ?? '',
                      })}
                      title={uiText('channels.disconnect_name', {
                        name: selected?.provider.name ?? '',
                      })}
                      disabled={busy}
                      onClick={() => confirmDisconnect(editing!)}
                    >
                      <Unlink size={16} aria-hidden="true" />
                    </Button>
                  </div>
                </div>
                {editing === 'telegram' && (
                  <div className="channel-authorized-account" data-analytics-private>
                    <span className="app-account-avatar" aria-hidden="true">
                      <UserRound size={18} />
                    </span>
                    <div className="compact-account-details">
                      <span className="channel-identity-label">
                        {uiText('channels.allowed_account')}
                      </span>
                      <span className="compact-account-name">
                        {telegramSetup?.pairedUser || uiText('channels.your_telegram')}
                      </span>
                      {telegramSetup?.pairedUsername && (
                        <span className="compact-account-email">
                          <bdi dir="ltr">@{telegramSetup.pairedUsername.replace(/^@/, '')}</bdi>
                        </span>
                      )}
                    </div>
                  </div>
                )}
                {editing === 'telegram' &&
                  !telegramSetup?.managed &&
                  (telegramStatus.waiting && pairingUrl ? (
                    <TelegramLink url={pairingUrl} title={uiText('channels.scan_another')}>
                      {uiText('channels.open_from_account')} <strong>Start</strong>
                      {uiText('channels.replaces_account')}
                    </TelegramLink>
                  ) : (
                    <Button
                      variant="ghost"
                      size="sm"
                      disabled={busy}
                      onClick={() => void pairingLink('telegram')}
                    >
                      {uiText('channels.link_another')}
                    </Button>
                  ))}
                {editing === 'telegram' && telegramUrl ? (
                  <TelegramChat key={telegramUrl} url={telegramUrl} />
                ) : editing === 'whatsapp' ? (
                  <div className="dialog-actions app-manage-actions">
                    <Button
                      variant="outline"
                      disabled={busy}
                      onClick={() => {
                        setFields({ connection: 'cloud' });
                        setStep(0);
                        setPolicy(false);
                      }}
                    >
                      {uiText('channels.update_connection')}
                    </Button>
                  </div>
                ) : null}
              </>
            ) : editing === 'telegram' ? (
              <>
                <DialogTitle className="channel-wizard-title">
                  <img src="/logos/telegram.svg" alt="" width={24} height={24} />
                  {telegramStatus.paired ? 'Telegram' : uiText('channels.connect_telegram')}
                </DialogTitle>
                <DialogDescription>{uiText('channels.private_only')}</DialogDescription>
                <TelegramSetup
                  setup={telegramSetup}
                  pairingUrl={pairingUrl}
                  fields={fields}
                  busy={busy || resuming}
                  error={error || loadError}
                  unavailable={!settings?.ready}
                  onField={(name, value) => setFields((current) => ({ ...current, [name]: value }))}
                  onVerify={(event) => void submit(event)}
                  onNewLink={() => void newTelegramLink()}
                />
                <div className="channel-wizard-actions">
                  {telegramSetup?.enabled && (
                    <Button
                      variant="ghost"
                      size="sm"
                      disabled={busy || resuming}
                      onClick={() => confirmDisconnect('telegram')}
                    >
                      {uiText('common.disconnect')}
                    </Button>
                  )}
                  {loadError && (
                    <Button
                      variant="outline"
                      size="sm"
                      disabled={loading || busy || resuming}
                      onClick={() => void load()}
                    >
                      {loading ? uiText('channels.retrying') : uiText('channels.retry_loading')}
                    </Button>
                  )}
                </div>
              </>
            ) : !whatsappCloud ? (
              <>
                <DialogTitle className="channel-wizard-title">
                  <img src="/logos/whatsapp.svg" alt="" width={24} height={24} />
                  {whatsappSetupHeading[whatsappStep].title}
                </DialogTitle>
                <DialogDescription>
                  {whatsappSetupHeading[whatsappStep].description}
                </DialogDescription>
                <WhatsAppSetup
                  setup={channels.find((item) => item.provider.id === 'whatsapp')?.setup}
                  busy={busy}
                  ready={Boolean(settings?.ready)}
                  error={error}
                  onSave={async (input) => (await save('whatsapp', input)).ok}
                  onRefresh={load}
                  onDisconnect={
                    selected?.setup?.managed ? undefined : () => confirmDisconnect('whatsapp')
                  }
                  onCloud={() => {
                    setFields({ connection: 'cloud' });
                    setPolicy(false);
                    setStep(0);
                  }}
                  onDone={close}
                  onPhone={selected?.setup?.managed ? undefined : () => pairingLink('whatsapp')}
                  onStep={setWhatsappStep}
                  lastMessageAt={
                    channels.find((item) => item.provider.id === 'whatsapp')?.lastMessageAt
                  }
                />
              </>
            ) : (
              <>
                <div className="channel-wizard-heading">
                  <img src="/logos/whatsapp.svg" alt="" width={24} height={24} />
                  <span>WhatsApp</span>
                  <small>
                    {uiText('channels.step_of', { step: step + 1, total: whatsappSteps().length })}
                  </small>
                </div>
                <DialogTitle>{whatsappSteps()[step]}</DialogTitle>
                <DialogDescription>
                  {step === 0 ? uiText('channels.small_steps') : uiText('channels.outside_chat')}
                </DialogDescription>
                {error && <Notice>{error}</Notice>}
                <form onSubmit={(event) => void submit(event)}>
                  <div className="channel-wizard-step" key={`${editing}:${step}`}>
                    <ChannelSetupStep
                      step={step}
                      fields={fields}
                      onField={(name, value) =>
                        setFields((current) => ({ ...current, [name]: value }))
                      }
                      policy={policy}
                      onPolicy={setPolicy}
                    />
                  </div>
                  <div className="channel-wizard-actions">
                    <Button
                      type="button"
                      variant="ghost"
                      size="sm"
                      disabled={busy}
                      onClick={() => (step ? setStep((value) => value - 1) : close())}
                    >
                      {step ? <ArrowLeft size={16} /> : null}
                      {step ? uiText('common.back') : uiText('common.cancel')}
                    </Button>
                    <Button type="submit" disabled={busy}>
                      {busy
                        ? uiText('channels.verifying')
                        : step === whatsappSteps().length - 1
                          ? uiText('channels.verify_save')
                          : uiText('common.continue')}
                      {!busy && step < whatsappSteps().length - 1 && <ArrowRight size={16} />}
                    </Button>
                  </div>
                </form>
              </>
            )}
          </DialogContent>
        </Dialog>
      </div>
    </div>
  );
}
