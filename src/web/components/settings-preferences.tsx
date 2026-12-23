import { useEffect, useId, useRef, useState } from 'react';
import type { AccountPreferences, AccountTheme } from '../../shared/account';
import { accountThemes, normalizeThemePreference, themeLabels } from '../../shared/account';
import type { ModelsResponse } from '../../shared/models';
import type { HourCycle } from '../../shared/contracts';
import type { AccountControls } from './account-menu';
import type { useDesktopSettings } from './desktop-settings';
import { Check, Minus, Monitor, Moon, Plus, Sun } from './icons';
import { Switch } from './check-controls';
import { Button, Loading, Notice, Toggle, ToggleGroup } from './ui';
import { SearchPicker } from './search-picker';
import { TimeZonePicker } from './time-zone-picker';
import { TimePicker } from './time-picker';
import { useSettingsDraft } from './settings-drafts';
import { SettingRow } from './setting-row';
import { usePageData } from '../hooks/use-page-data';
import { errorMessage } from '../lib/api';
import {
  desktopRuntimeAvailable,
  desktopZoomAvailable,
  getDesktopZoomFactor,
  setDesktopZoomFactor,
  type DesktopSettingsChange,
} from '../lib/desktop';
import { savePreferences } from '../lib/preferences';
import { localeRegion } from '../../shared/date-locale';
import { projectUrl } from '../../shared/app-links';
import {
  dateFormatFrom,
  formatCalendarDate,
  formatClockTime,
  dayKey,
  formatTime,
  regionLocale,
  regions,
  useBrowserRegion,
  usesTwelveHourClock,
} from '../lib/date-format';
import {
  currentInterfaceLanguage,
  setInterfaceChoice,
  uiText,
  useInterfaceChoice,
  useInterfaceLanguage,
  type InterfaceChoice,
} from '../lib/chat-language';

const clocks: Array<{ value: HourCycle; label: string }> = [
  {
    value: 'auto',
    get label() {
      return uiText('common.automatic');
    },
  },
  { value: 'h12', label: '12-hour' },
  { value: 'h23', label: '24-hour' },
];
const regionLabels = {
  get choose() {
    return uiText('common.choose_region');
  },
  get search() {
    return uiText('common.search_regions');
  },
  get placeholder() {
    return uiText('settings.search_country_or_region');
  },
  get clear() {
    return uiText('settings.clear_region_search');
  },
  get list() {
    return uiText('common.regions');
  },
  get empty() {
    return uiText('settings.no_regions_found');
  },
};
const fontSizeSteps = [0.75, 0.8, 0.9, 1, 1.1, 1.25, 1.5, 1.75, 2];

const languageChoices: InterfaceChoice[] = ['system', 'ar', 'en'];

function ThemePreview({ theme }: { theme: AccountTheme }) {
  return (
    <span className={`account-theme-sample ${theme}`} aria-hidden="true">
      {(theme === 'system' ? ['light', 'dark'] : [theme]).map((appearance) => (
        <span className={`account-theme-scene ${appearance}`} key={appearance}>
          <i>
            <em />
            <em />
            <em />
          </i>
          <span>
            <b />
            <b />
            <b />
            <em />
          </span>
        </span>
      ))}
    </span>
  );
}

function FontSizeControls() {
  useInterfaceLanguage();
  const id = useId();
  const [factor, setFactor] = useState<number | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const pending = useRef(false);
  const revision = useRef(0);
  useEffect(() => {
    let active = true;
    const refresh = () => {
      if (pending.current) return;
      const current = ++revision.current;
      void getDesktopZoomFactor().then(
        (value) => {
          if (active && revision.current === current) {
            setFactor(value);
            setError('');
          }
        },
        (cause) => {
          if (active && revision.current === current) {
            setFactor(null);
            setError(errorMessage(cause));
          }
        },
      );
    };
    refresh();
    window.addEventListener('resize', refresh);
    window.addEventListener('focus', refresh);
    return () => {
      active = false;
      window.removeEventListener('resize', refresh);
      window.removeEventListener('focus', refresh);
    };
  }, []);
  async function change(value: number) {
    if (pending.current) return;
    pending.current = true;
    const current = ++revision.current;
    setBusy(true);
    setError('');
    try {
      const saved = await setDesktopZoomFactor(value);
      if (revision.current === current) setFactor(saved);
    } catch (cause) {
      if (revision.current === current) {
        setError(errorMessage(cause));
        try {
          const actual = await getDesktopZoomFactor();
          if (revision.current === current) setFactor(actual);
        } catch {
          if (revision.current === current) setFactor(null);
        }
      }
    } finally {
      pending.current = false;
      setBusy(false);
    }
  }
  const percent = factor === null ? null : Math.round(factor * 100);
  const smaller =
    percent === null
      ? undefined
      : [...fontSizeSteps].reverse().find((value) => Math.round(value * 100) < percent);
  const larger =
    percent === null ? undefined : fontSizeSteps.find((value) => Math.round(value * 100) > percent);
  return (
    <>
      <SettingRow className="account-font-size" label={uiText('common.font_size')} labelId={id}>
        <div className="account-font-size-actions" role="group" aria-labelledby={id}>
          <div className="settings-segmented account-font-size-stepper">
            <Button
              type="button"
              size="icon"
              variant="ghost"
              aria-label={uiText('settings.decrease_font_size')}
              disabled={busy || smaller === undefined}
              onClick={() => {
                if (smaller !== undefined) void change(smaller);
              }}
            >
              <Minus size={16} aria-hidden="true" />
            </Button>
            <output aria-live="polite">{percent === null ? '—' : `${percent}%`}</output>
            <Button
              type="button"
              size="icon"
              variant="ghost"
              aria-label={uiText('settings.increase_font_size')}
              disabled={busy || larger === undefined}
              onClick={() => {
                if (larger !== undefined) void change(larger);
              }}
            >
              <Plus size={16} aria-hidden="true" />
            </Button>
          </div>
          <Button
            type="button"
            size="sm"
            variant="ghost"
            aria-label={uiText('settings.reset_font_size_to_100')}
            disabled={busy || factor === null || Math.abs(factor - 1) < 0.001}
            onClick={() => void change(1)}
          >
            {uiText('common.reset')}
          </Button>
        </div>
      </SettingRow>
      {error && <Notice>{error}</Notice>}
    </>
  );
}

export function GeneralPreferences({
  account,
  native,
  desktop,
}: {
  account: AccountControls;
  native: ReturnType<typeof useDesktopSettings>;
  desktop: boolean;
}) {
  useInterfaceLanguage();
  const {
    data,
    loading,
    error: loadError,
    refresh,
  } = usePageData<AccountPreferences>('/api/preferences');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const controller = useRef<AbortController | null>(null);
  const active = useRef(true);
  const id = useId();
  const detected = useBrowserRegion();
  const languageChoice = useInterfaceChoice();
  const [example] = useState(() => new Date());
  useEffect(() => {
    active.current = true;
    return () => {
      active.current = false;
      controller.current?.abort();
    };
  }, []);
  useSettingsDraft('general', { changes: [], busy, save: async () => !busy, discard: () => {} });
  async function save(change: Partial<AccountPreferences>) {
    if (controller.current) return;
    const request = new AbortController();
    controller.current = request;
    setBusy(true);
    setError('');
    try {
      await savePreferences(change, request.signal);
    } catch (cause) {
      if (!request.signal.aborted) setError(errorMessage(cause));
    } finally {
      if (controller.current === request) {
        controller.current = null;
        if (!request.signal.aborted) setBusy(false);
      }
    }
  }
  function saveNative(change: DesktopSettingsChange) {
    setError('');
    void native.save(change).catch((cause) => {
      if (active.current) setError(errorMessage(cause));
    });
  }
  const theme = normalizeThemePreference(desktop ? native.settings?.theme : account.theme);
  const themeBusy = desktop ? native.busy || !native.settings : account.saving;
  const region = data ? (localeRegion(data.locale) ?? 'auto') : 'auto';
  const names = new Intl.DisplayNames([currentInterfaceLanguage()], { type: 'region' });
  const regionOptions = [
    {
      value: 'auto',
      label: uiText('common.automatic_2', { detected: names.of(detected) ?? detected }),
      keywords: uiText('common.location', { detected }),
    },
    ...[...new Set([region, detected, ...regions])]
      .filter((value) => value !== 'auto')
      .map((value) => ({ value, label: names.of(value) ?? value, keywords: value }))
      .sort((a, b) => a.label.localeCompare(b.label, currentInterfaceLanguage())),
  ];
  const format = data ? dateFormatFrom(data) : null;
  return (
    <>
      <section className="account-region" aria-labelledby={`${id}-appearance`}>
        <h3 id={`${id}-appearance`}>{uiText('common.appearance')}</h3>
        <SettingRow
          label={uiText('common.theme')}
          labelId={`${id}-theme`}
          className="account-theme-row"
          description={uiText('settings.use_light_or_dark_colors')}
        >
          <ToggleGroup
            className="account-theme-previews"
            aria-labelledby={`${id}-theme`}
            value={theme ? [theme] : ([] as AccountTheme[])}
            disabled={themeBusy}
            onValueChange={([value]) => {
              if (!value) return;
              setError('');
              void (desktop ? native.save({ theme: value }) : account.onTheme(value)).catch(
                (cause) => {
                  if (active.current) setError(errorMessage(cause));
                },
              );
            }}
          >
            {accountThemes.map((value) => {
              const Icon = value === 'system' ? Monitor : value === 'light' ? Sun : Moon;
              const label =
                value === 'system' || value === 'light' || value === 'dark'
                  ? uiText(`theme.${value}`)
                  : themeLabels[value];
              return (
                <Toggle key={value} value={value} aria-label={uiText('common.theme_2', { label })}>
                  <ThemePreview theme={value} />
                  <span className="account-theme-label">
                    <Icon size={18} aria-hidden="true" />
                    {label}
                    <span className="account-theme-check">
                      {theme === value && <Check size={14} aria-hidden="true" />}
                    </span>
                  </span>
                </Toggle>
              );
            })}
          </ToggleGroup>
        </SettingRow>
        <SettingRow
          label={uiText('settings.language')}
          labelId={`${id}-language`}
          description={uiText('settings.language_hint')}
        >
          <ToggleGroup
            className="settings-segmented"
            aria-labelledby={`${id}-language`}
            value={[languageChoice]}
            onValueChange={([value]) => {
              if (value) void setInterfaceChoice(value);
            }}
          >
            {languageChoices.map((value) => (
              <Toggle
                key={value}
                value={value}
                lang={value === 'system' ? undefined : value}
                render={<Button size="sm" variant="ghost" />}
              >
                {uiText(`settings.language_${value}`)}
              </Toggle>
            ))}
          </ToggleGroup>
        </SettingRow>
        {desktop && desktopZoomAvailable() && <FontSizeControls />}
      </section>
      <section className="account-region" aria-labelledby={`${id}-date`}>
        <header className="settings-subheading">
          <h3 id={`${id}-date`}>{uiText('settings.date_time')}</h3>
          {format && (
            <time
              className="settings-date-example"
              dateTime={example.toISOString()}
              aria-label={uiText('settings.date_and_time_example')}
            >
              <span>{formatCalendarDate(dayKey(example, format), format)}</span>
              <span>{formatTime(example, format)}</span>
            </time>
          )}
        </header>
        {data && format ? (
          <>
            <SettingRow
              label={uiText('common.region')}
              labelId={`${id}-region`}
              description={uiText('settings.date_and_number_formatting')}
            >
              <SearchPicker
                value={region}
                options={regionOptions}
                labels={regionLabels}
                labelledBy={`${id}-region`}
                disabled={busy}
                onChange={(value) => {
                  if (value !== region)
                    void save({ locale: value === 'auto' ? null : regionLocale(value) });
                }}
              />
            </SettingRow>
            <SettingRow label={uiText('common.clock')} labelId={`${id}-clock`}>
              <ToggleGroup
                className="settings-segmented"
                aria-labelledby={`${id}-clock`}
                value={[data.hourCycle]}
                disabled={busy}
                onValueChange={([value]) => {
                  if (value) void save({ hourCycle: value });
                }}
              >
                {clocks.map((option) => (
                  <Toggle
                    key={option.value}
                    value={option.value}
                    render={<Button size="sm" variant="ghost" />}
                  >
                    {option.label}
                  </Toggle>
                ))}
              </ToggleGroup>
            </SettingRow>
            <SettingRow
              label={uiText('common.time_zone')}
              labelId={`${id}-zone`}
              description={uiText('settings.used_for_schedules_and_quiet')}
            >
              <TimeZonePicker
                value={format.timeZone}
                labelledBy={`${id}-zone`}
                disabled={busy}
                onChange={(timeZone) => {
                  if (timeZone !== data.timeZone) void save({ timeZone });
                }}
              />
            </SettingRow>
          </>
        ) : loading ? (
          <Loading />
        ) : (
          <Notice>
            {loadError || uiText('settings.date_and_time_settings_could')}
            <Button variant="ghost" size="sm" onClick={() => void refresh()}>
              {uiText('common.try_again')}
            </Button>
          </Notice>
        )}
      </section>
      {desktop && native.settings && (
        <section className="account-region" aria-labelledby={`${id}-desktop`}>
          <h3 id={`${id}-desktop`}>{uiText('common.desktop_app')}</h3>
          <SettingRow
            label={uiText('settings.open_at_login')}
            description={uiText('settings.starts_nod_in_the_background')}
          >
            <Switch
              checked={native.settings.launchAtLogin}
              disabled={native.busy}
              aria-label={uiText('settings.open_at_login')}
              onCheckedChange={(launchAtLogin) => saveNative({ launchAtLogin })}
            />
          </SettingRow>
          {desktopRuntimeAvailable() && (
            <SettingRow
              label={uiText('settings.keep_this_computer_awake_when')}
              description={uiText('settings.schedules_and_phone_messages_keep')}
            >
              <Switch
                checked={native.settings.keepAwake}
                disabled={native.busy}
                aria-label={uiText('settings.keep_this_computer_awake_when')}
                onCheckedChange={(keepAwake) => saveNative({ keepAwake })}
              />
            </SettingRow>
          )}
        </section>
      )}
      <section className="account-region" aria-labelledby={`${id}-about`}>
        <h3 id={`${id}-about`}>{uiText('common.about')}</h3>
        <SettingRow
          label={uiText('common.community')}
          description={
            <>
              {uiText('settings.report_problems_and_share_ideas')}{' '}
              <a href={`${projectUrl}/issues`} target="_blank" rel="noreferrer">
                {uiText('settings.nod_github_issues')}
              </a>
              .
            </>
          }
        />
      </section>
      {error && <Notice>{error}</Notice>}
    </>
  );
}

export function QuietHours() {
  useInterfaceLanguage();
  const {
    data,
    loading,
    error: loadError,
    refresh,
  } = usePageData<AccountPreferences>('/api/preferences');
  const unpriced = usePageData<ModelsResponse>('/api/models').data?.unpricedPreparationModel;
  const [pending, setPending] = useState<Partial<AccountPreferences>>({});
  const [errors, setErrors] = useState<Partial<Record<keyof AccountPreferences, string>>>({});
  const active = useRef(true);
  const sequence = useRef(0);
  const latest = useRef<Partial<Record<keyof AccountPreferences, number>>>({});
  const waiting = useRef(new Map<keyof AccountPreferences, ReturnType<typeof setTimeout>>());
  const id = useId();
  useEffect(() => {
    active.current = true;
    const timers = waiting.current;
    return () => {
      active.current = false;
      for (const timer of timers.values()) clearTimeout(timer);
      timers.clear();
    };
  }, []);
  useSettingsDraft('quiet-hours', {
    changes: [],
    busy: Object.keys(pending).length > 0,
    save: async () => !Object.keys(pending).length,
    discard: () => {},
  });
  const draft = data && { ...data, ...pending };
  const format = data ? dateFormatFrom(data) : null;
  const error = Object.values(errors).find(Boolean) ?? '';
  function finish(keys: Array<keyof AccountPreferences>, request: number, message: string) {
    if (!active.current) return;
    const current = keys.filter(
      (key) => latest.current[key] === request && !waiting.current.has(key),
    );
    if (!current.length) return;
    setPending((values) =>
      Object.fromEntries(
        Object.entries(values).filter(
          ([key]) => !current.includes(key as keyof AccountPreferences),
        ),
      ),
    );
    setErrors((values) => {
      const nextErrors = { ...values };
      for (const key of current) {
        if (message) nextErrors[key] = message;
        else delete nextErrors[key];
      }
      return nextErrors;
    });
  }
  function send(next: Partial<AccountPreferences>) {
    const keys = Object.keys(next) as Array<keyof AccountPreferences>;
    const request = ++sequence.current;
    for (const key of keys) {
      latest.current[key] = request;
      waiting.current.delete(key);
    }
    savePreferences(next).then(
      () => finish(keys, request, ''),
      (cause) => finish(keys, request, errorMessage(cause)),
    );
  }
  function change(next: Partial<AccountPreferences>, delay = 0) {
    setPending((current) => ({ ...current, ...next }));
    const keys = Object.keys(next) as Array<keyof AccountPreferences>;
    for (const key of keys) clearTimeout(waiting.current.get(key));
    if (!delay) return send(next);
    const timer = setTimeout(() => send(next), delay);
    for (const key of keys) waiting.current.set(key, timer);
  }
  if (!data || !draft || !format)
    return loading ? (
      <Loading />
    ) : (
      <Notice>
        {loadError || uiText('settings.quiet_hours_could_not_be')}
        <Button variant="ghost" size="sm" onClick={() => void refresh()}>
          {uiText('common.try_again')}
        </Button>
      </Notice>
    );
  return (
    <>
      <section className="account-region">
        <SettingRow
          label={uiText('common.proactive_work')}
          labelId={`${id}-proactive`}
          description={uiText('settings.nod_checks_your_email_and')}
        >
          <Switch
            checked={!draft.proactivePaused}
            aria-labelledby={`${id}-proactive`}
            onCheckedChange={(enabled) => change({ proactivePaused: !enabled })}
          />
        </SettingRow>
        {!draft.proactivePaused && unpriced && (
          <Notice kind="info">{uiText('settings.has_no_price_so_proactive', { unpriced })}</Notice>
        )}
      </section>
      <section className="account-region account-quiet-hours">
        <SettingRow
          label={uiText('common.quiet_hours')}
          labelId={`${id}-heading`}
          description={uiText('settings.pause_routine_proactive_work_and')}
        >
          <Switch
            checked={draft.quietHoursEnabled}
            aria-labelledby={`${id}-heading`}
            onCheckedChange={(quietHoursEnabled) => change({ quietHoursEnabled })}
          />
        </SettingRow>
        {draft.quietHoursEnabled && (
          <div
            className="account-quiet-times"
            data-cycle={usesTwelveHourClock(format) ? 'h12' : 'h23'}
          >
            <TimePicker
              id={`${id}-start`}
              label={uiText('common.from')}
              format={format}
              value={draft.quietStart}
              onChange={(quietStart) => change({ quietStart }, 600)}
            />
            <TimePicker
              id={`${id}-end`}
              label={uiText('common.until')}
              format={format}
              value={draft.quietEnd}
              onChange={(quietEnd) => change({ quietEnd }, 600)}
            />
          </div>
        )}
        {error && <Notice>{error}</Notice>}
      </section>
    </>
  );
}
