import './devices-settings.css';
import { lazy, Suspense, useEffect, useState } from 'react';
import { Switch } from './check-controls';
import { SettingRow } from './setting-row';
import { Button, Input, Notice } from './ui';
import { api, errorMessage, post } from '../lib/api';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';
import { formatDateTime, useDateFormat } from '../lib/date-format';
import { usePageData } from '../hooks/use-page-data';
import { readUiPreference, writeUiPreference } from '../lib/ui-preferences';

const QrCode = lazy(() => import('qrcode.react').then((module) => ({ default: module.QRCodeSVG })));

type Device = {
  id: string;
  name: string;
  createdAt: string;
  lastSeenAt: string | null;
  route: 'direct' | 'relay' | null;
  connected: boolean;
};
type Status = {
  available: boolean;
  enabled: boolean;
  running: boolean;
  problem: string | null;
  codeExpiresAt: string | null;
  devices: Device[];
};
type Code = { code: string; expiresAt: string };
const path = '/api/devices';
const watchCodeMs = 2000;
const watchDevicesMs = 15000;

function remaining(milliseconds: number) {
  const seconds = Math.ceil(milliseconds / 1000);
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`;
}

function phoneBrowser() {
  if (!window.isSecureContext || window.matchMedia?.('(display-mode: standalone)').matches)
    return null;
  const { standalone } = navigator as Navigator & { standalone?: boolean };
  if (standalone !== undefined) return standalone ? null : 'ios';
  const agent = navigator.userAgent;
  return /Android/.test(agent) && !/; wv\)/.test(agent) ? 'android' : null;
}

function HomeScreenHint() {
  useInterfaceLanguage();
  const [dismissed, setDismissed] = useState(
    () => readUiPreference('nod.home-screen-hint') === 'dismissed',
  );
  const platform = phoneBrowser();
  if (dismissed || !platform) return null;
  return (
    <section className="account-region">
      <SettingRow
        label={uiText('devices.home_screen')}
        description={uiText(
          platform === 'ios' ? 'devices.home_screen_ios' : 'devices.home_screen_android',
        )}
      >
        <Button
          variant="secondary"
          size="sm"
          onClick={() => {
            writeUiPreference('nod.home-screen-hint', 'dismissed');
            setDismissed(true);
          }}
        >
          {uiText('common.got_it')}
        </Button>
      </SettingRow>
    </section>
  );
}

export function DevicesSettings({ shown }: { shown: boolean }) {
  useInterfaceLanguage();
  const dates = useDateFormat();
  const { data, error: loadError, update, refresh } = usePageData<Status>(path);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [name, setName] = useState('');
  const [code, setCode] = useState<Code | null>(null);
  const [copied, setCopied] = useState(false);
  const [now, setNow] = useState(Date.now);
  const left = code ? Date.parse(code.expiresAt) - now : 0;
  const waiting = shown && left > 0;
  const watching = shown && !!data?.enabled && !!data.devices.length;
  useEffect(() => {
    if (!waiting && !watching) return undefined;
    const timer = window.setInterval(() => void refresh(), waiting ? watchCodeMs : watchDevicesMs);
    return () => window.clearInterval(timer);
  }, [waiting, watching, refresh]);
  useEffect(() => {
    if (!waiting) return undefined;
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [waiting]);
  const used = !!code && data?.codeExpiresAt === null && left > 0;
  useEffect(() => {
    if (used) setCode(null);
  }, [used]);
  if (!data) return loadError ? <Notice>{loadError}</Notice> : null;
  if (!data.available)
    return (
      <>
        <p className="field-hint">{uiText('devices.desktop_only')}</p>
        <HomeScreenHint />
      </>
    );

  async function run(action: () => Promise<void>) {
    setBusy(true);
    setError('');
    try {
      await action();
    } catch (failure) {
      setError(errorMessage(failure));
    } finally {
      setBusy(false);
    }
  }

  const change = (method: string, url: string, body?: object) =>
    run(async () => {
      await api(url, { method, ...(body ? { body: JSON.stringify(body) } : {}) });
      await refresh();
    });

  const add = () =>
    run(async () => {
      const made = await post<Code>(`${path}/pairing`, { name });
      setNow(Date.now());
      setCopied(false);
      await refresh();
      setCode(made);
    });

  function status(device: Device) {
    if (device.connected)
      return uiText(
        device.route === 'relay' ? 'devices.connected_relay' : 'devices.connected_direct',
      );
    if (!device.lastSeenAt) return uiText('devices.never');
    return uiText(device.route === 'relay' ? 'devices.seen_relay' : 'devices.seen_direct', {
      time: formatDateTime(device.lastSeenAt, dates),
    });
  }

  const label = uiText('devices.access');
  return (
    <>
      <section className="account-region" dir="auto">
        <SettingRow label={label} description={uiText('devices.access_description')}>
          <Switch
            checked={data.enabled}
            disabled={busy}
            aria-label={label}
            onCheckedChange={(enabled) => {
              setCode(null);
              void run(async () => {
                const saved = await api<Status>(path, {
                  method: 'PATCH',
                  body: JSON.stringify({ enabled }),
                });
                update(() => saved);
              });
            }}
          />
        </SettingRow>
        {data.problem && <Notice>{data.problem}</Notice>}
        {error && <Notice onDismiss={() => setError('')}>{error}</Notice>}
      </section>
      {data.enabled && data.running && (
        <section className="account-region" dir="auto">
          {code && left > 0 ? (
            <div className="devices-pairing" data-analytics-private>
              <Suspense fallback={<div className="devices-code-image" />}>
                <div className="devices-code-image">
                  <QrCode
                    value={code.code}
                    size={220}
                    marginSize={4}
                    title={uiText('devices.qr')}
                  />
                </div>
              </Suspense>
              <div className="devices-pairing-text">
                <p>{uiText('devices.scan')}</p>
                <code dir="ltr">{code.code}</code>
                <p className="field-hint" role="timer">
                  {uiText('devices.expires', { time: remaining(left) })}
                </p>
                <div className="devices-actions">
                  <Button
                    variant="secondary"
                    size="sm"
                    onClick={() =>
                      void run(async () => {
                        await navigator.clipboard.writeText(code.code);
                        setCopied(true);
                      })
                    }
                  >
                    {uiText(copied ? 'common.copied' : 'devices.copy')}
                  </Button>
                  <Button
                    variant="ghost"
                    size="sm"
                    disabled={busy}
                    onClick={() => {
                      setCode(null);
                      void change('DELETE', `${path}/pairing`);
                    }}
                  >
                    {uiText('common.cancel')}
                  </Button>
                </div>
              </div>
            </div>
          ) : (
            <form
              className="devices-add"
              onSubmit={(event) => {
                event.preventDefault();
                void add();
              }}
            >
              <Input
                value={name}
                maxLength={60}
                placeholder={uiText('devices.name')}
                aria-label={uiText('devices.name')}
                onChange={(event) => setName(event.target.value)}
              />
              <Button type="submit" size="sm" disabled={busy}>
                {uiText(busy ? 'devices.preparing' : 'devices.add')}
              </Button>
              {code && <p className="field-hint">{uiText('devices.expired')}</p>}
            </form>
          )}
        </section>
      )}
      {data.devices.length > 0 && (
        <section className="account-region" dir="auto">
          <h3 className="settings-subheading">{uiText('devices.paired')}</h3>
          {data.devices.map((device) => (
            <SettingRow
              key={device.id}
              label={<bdi>{device.name}</bdi>}
              description={status(device)}
            >
              <Button
                variant="ghost"
                size="sm"
                disabled={busy}
                aria-label={uiText('devices.remove_named', { name: device.name })}
                onClick={() => void change('DELETE', `${path}/${device.id}`)}
              >
                {uiText('devices.remove')}
              </Button>
            </SettingRow>
          ))}
        </section>
      )}
    </>
  );
}
