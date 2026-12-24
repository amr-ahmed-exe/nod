import { focusMessage } from '../lib/bots';
import {
  lazy,
  Suspense,
  useCallback,
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
} from 'react';
import { ArrowUpRight } from './icons';
import { ArrowLeft } from './common-icons';
import { usePhoneLayout } from '../hooks/use-phone-layout';
import type { AccountControls, AccountTab } from './account-menu';
import { Switch } from './check-controls';
import { Button, Dialog, DialogContent, DialogDescription, DialogTitle, Notice } from './ui';
import { BackupSettings } from './backup-settings';
import { DataSharing } from './data-sharing';
import { SettingRow } from './setting-row';
import { CommandsSettings } from './commands-settings';
import { ApprovalCheckSettings } from './approval-check-settings';
import { LocalFilesSettings } from './local-files-settings';
import { ComputerUseSettings } from './computer-use-settings';
import { PrivateBrowserSettings } from './image-update';
import { ChromeBrowserSettings } from './chrome-browser-settings';
import { CliToolsSettings } from './cli-tools-settings';
import { EgoBrowserSettings } from './ego-browser-settings';
import { DevicesSettings } from './devices-settings';
import { ModelSettings } from './models';
import { VoiceSettings } from './voice-settings';
import { Memory, type MemoryNavigationState } from '../pages/memory';
import { GeneralPreferences, QuietHours } from './settings-preferences';
import {
  SettingsDraftContext,
  useSettingsDrafts,
  type RegisteredSettingsDraft,
} from './settings-drafts';
import { BrowserNotificationSettings } from './browser-notifications';
import { useDesktopSettings } from './desktop-settings';
import {
  desktopRuntimeAvailable,
  desktopSettingsAvailable,
  removeDesktopData,
} from '../lib/desktop';
import { backTo, guardNavigation, navigate } from '../lib/navigation';
import { SettingsNav } from './settings-nav';
import { captureAnalytics, type AnalyticsProperties } from '../lib/analytics';
import { errorMessage } from '../lib/api';

import { isSettingsPage, settingsListPath, settingsSections } from '../lib/settings-sections';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

const Usage = lazy(() =>
  Promise.all([
    import('../pages/usage'),
    import('../pages/usage.css'),
    import('./workspace-command.css'),
    import('./vault-details.css'),
  ]).then(([m]) => ({ default: m.Usage })),
);
const Vault = lazy(() =>
  Promise.all([
    import('../pages/vault'),
    import('../pages/usage.css'),
    import('./vault-details.css'),
  ]).then(([m]) => ({ default: m.Vault })),
);

export function AccountSettings({
  account,
  open,
  list,
  initialTab,
  openRequest,
  onOpenChange,
  onSection,
  onReplayOnboarding,
  onOpenSource,
}: {
  account: AccountControls;
  open: boolean;
  list: boolean;
  initialTab: AccountTab;
  openRequest: number;
  onOpenChange(open: boolean): void;
  onSection(tab: AccountTab, trigger?: HTMLElement): void;
  onReplayOnboarding?(): void;
  onOpenSource?(messageId: string, botId?: string): void;
}) {
  useInterfaceLanguage();
  const id = useId();
  const desktop = desktopSettingsAvailable();
  const phone = usePhoneLayout();
  const listView = phone && list;
  const native = useDesktopSettings(desktop && open);
  const { drafts, register } = useSettingsDrafts();
  const selected =
    settingsSections.find((section) => section.label === initialTab) ?? settingsSections[0];
  const section = selected.id;
  const [voiceBusy, setVoiceBusy] = useState(false);
  const [saving, setSaving] = useState(false);
  const [review, setReview] = useState(false);
  const [leaving, setLeaving] = useState(false);
  const [error, setError] = useState('');
  const [privacyError, setPrivacyError] = useState('');
  const [removing, setRemoving] = useState(false);
  const [skillImport, setSkillImport] = useState(0);
  const [pagesVisited, setPagesVisited] = useState(false);
  if (!pagesVisited && (section === 'usage' || section === 'vault')) setPagesVisited(true);
  const content = useRef<HTMLDivElement | null>(null);
  const reviewTitle = useRef<HTMLHeadingElement>(null);
  const exitAction = useRef<(() => void) | null>(null);
  const memorySourceView = useRef<{ ownerId: string; view: MemoryNavigationState } | null>(null);
  const allowExit = useRef(false);
  const active = useRef(true);
  const current = useRef({ drafts, busy: false });
  const busy =
    saving ||
    voiceBusy ||
    native.busy ||
    account.saving ||
    removing ||
    drafts.some((draft) => draft.busy);
  current.current = { drafts, busy };
  const changed = drafts.filter((draft) => draft.changes.length);
  const changes = changed.flatMap((draft) => draft.changes);
  const footerChanges = changed.filter((draft) => !draft.inline).flatMap((draft) => draft.changes);
  const recorded = useRef('');
  const runExit = useCallback((action: () => void) => {
    allowExit.current = true;
    action();
    queueMicrotask(() => {
      allowExit.current = false;
    });
  }, []);
  const requestExit = useCallback(
    (action: () => void) => {
      if (current.current.busy) {
        setError(uiText('settings.wait'));
        return false;
      }
      if (current.current.drafts.some((draft) => draft.changes.length)) {
        exitAction.current = action;
        setLeaving(true);
        setReview(true);
        return false;
      }
      runExit(action);
      return true;
    },
    [runExit],
  );
  useEffect(() => {
    active.current = true;
    return () => {
      active.current = false;
    };
  }, []);
  useEffect(() => {
    if (!open) return;
    return guardNavigation((path, proceed) => {
      if (allowExit.current || isSettingsPage(path.split(/[?#]/, 1)[0])) return true;
      if (!current.current.busy && !current.current.drafts.some((draft) => draft.changes.length))
        return true;
      requestExit(proceed);
      return false;
    });
  }, [open, requestExit]);
  useEffect(() => {
    const unload = (event: BeforeUnloadEvent) => {
      if (
        open &&
        (current.current.busy || current.current.drafts.some((draft) => draft.changes.length))
      )
        event.preventDefault();
    };
    window.addEventListener('beforeunload', unload);
    return () => window.removeEventListener('beforeunload', unload);
  }, [open]);
  useLayoutEffect(() => {
    if (!open) {
      setReview(false);
      exitAction.current = null;
      setLeaving(false);
      return;
    }
    setError('');
    memorySourceView.current = null;
    const frame = requestAnimationFrame(() => {
      content.current?.scrollTo({ top: 0 });
      if (listView) return;
      const heading = document.getElementById(`${id}-${selected.id}`);
      const target = heading?.checkVisibility()
        ? heading
        : heading?.parentElement?.querySelector<HTMLElement>('[data-vault-title]');
      target?.focus({ preventScroll: true });
    });
    return () => cancelAnimationFrame(frame);
  }, [open, selected.id, openRequest, listView]);
  useEffect(() => {
    if (!open) return;
    const key = `${openRequest}:${section}`;
    if (recorded.current === key || section === 'usage' || section === 'vault') return;
    recorded.current = key;
    captureAnalytics('settings_viewed', {
      tab: section as AnalyticsProperties<'settings_viewed'>['tab'],
    });
  }, [open, openRequest, section]);
  async function saveAll(leave: boolean) {
    if (current.current.busy) return;
    const scoped = (drafts: RegisteredSettingsDraft[]) =>
      drafts.filter((draft) => leave || !draft.inline);
    const pending = scoped(current.current.drafts).filter((draft) => draft.changes.length);
    setSaving(true);
    setError('');
    let success = true;
    for (const draft of pending) {
      const latest = current.current.drafts.find((entry) => entry.id === draft.id);
      if (!latest || latest.revision !== draft.revision) {
        if (latest?.changes.length) success = false;
        continue;
      }
      try {
        if (!(await draft.save())) success = false;
      } catch (cause) {
        success = false;
        if (active.current) setError(errorMessage(cause));
      }
    }
    await new Promise<void>((resolve) => requestAnimationFrame(() => resolve()));
    if (!active.current) return;
    setSaving(false);
    if (!success || scoped(current.current.drafts).some((draft) => draft.changes.length)) {
      setError(uiText('settings.some'));
      return;
    }
    setReview(false);
    if (leave && exitAction.current) {
      const action = exitAction.current;
      exitAction.current = null;
      setLeaving(false);
      runExit(action);
    }
  }
  function discardAll(leave: boolean) {
    if (current.current.busy) return;
    for (const draft of current.current.drafts) if (leave || !draft.inline) draft.discard();
    setError('');
    setReview(false);
    if (leave && exitAction.current) {
      const action = exitAction.current;
      exitAction.current = null;
      setLeaving(false);
      runExit(action);
    }
  }
  const source = (messageId: string, view: MemoryNavigationState, botId?: string) =>
    requestExit(() => {
      memorySourceView.current = { ownerId: account.user.id, view };
      if (onOpenSource) onOpenSource(messageId, botId);
      else focusMessage(messageId, botId);
    });
  return (
    <SettingsDraftContext.Provider value={register}>
      <Dialog
        open={open}
        onOpenChange={(next, details) => {
          if (next) return;
          if (
            (details.reason === 'escape-key' && details.event.defaultPrevented) ||
            !requestExit(() => onOpenChange(false))
          )
            details.cancel();
        }}
      >
        <DialogContent
          className="account-settings settings-dialog"
          initialFocus={() => (listView ? null : document.getElementById(`${id}-${selected.id}`))}
          finalFocus={false}
          data-phone-view={phone ? (listView ? 'list' : 'section') : undefined}
        >
          <DialogTitle className="sr-only">{uiText('common.settings')}</DialogTitle>
          {phone && (
            <header className="settings-phone-bar">
              <Button
                variant="ghost"
                size="icon"
                aria-label={uiText(listView ? 'common.close_2' : 'phone.back_to_settings')}
                onClick={() =>
                  listView ? requestExit(() => onOpenChange(false)) : backTo(settingsListPath)
                }
              >
                <ArrowLeft size={20} aria-hidden="true" />
              </Button>
              <span className="settings-phone-title">
                {listView ? uiText('common.settings') : selected.title()}
              </span>
            </header>
          )}
          <SettingsNav active={section} onSection={onSection} />
          <div className="settings-main">
            <div className="settings-scroll" ref={content}>
              <div className="account-settings-body">
                {native.error && (
                  <Notice>
                    {native.error}
                    {!native.settings && (
                      <Button variant="ghost" size="sm" onClick={() => void native.refresh()}>
                        {uiText('common.try')}
                      </Button>
                    )}
                  </Notice>
                )}
                <section
                  className="settings-category"
                  aria-labelledby={`${id}-general`}
                  hidden={section !== 'general'}
                >
                  <h2 id={`${id}-general`} tabIndex={-1}>
                    {uiText('common.general')}
                  </h2>
                  <GeneralPreferences account={account} native={native} desktop={desktop} />
                  {onReplayOnboarding && (
                    <section className="account-region">
                      <SettingRow label={uiText('common.onboarding')}>
                        <Button
                          variant="secondary"
                          size="sm"
                          onClick={() => requestExit(onReplayOnboarding)}
                        >
                          {uiText('common.replay')}
                        </Button>
                      </SettingRow>
                    </section>
                  )}
                </section>
                <section
                  className="settings-category"
                  aria-labelledby={`${id}-notifications`}
                  hidden={section !== 'notifications'}
                >
                  <h2 id={`${id}-notifications`} tabIndex={-1}>
                    {uiText('common.notifications')}
                  </h2>
                  {desktop ? (
                    <section className="account-region">
                      <SettingRow
                        label={uiText('common.notifications')}
                        description={uiText('settings.if_they')}
                      >
                        <Switch
                          checked={native.settings?.notifications ?? false}
                          disabled={native.busy || !native.settings}
                          aria-label={uiText('common.notifications')}
                          onCheckedChange={(notifications) =>
                            void native.save({ notifications }).catch(() => {})
                          }
                        />
                      </SettingRow>
                      <SettingRow label={uiText('settings.play_a')}>
                        <Switch
                          checked={native.settings?.notificationSound ?? false}
                          disabled={
                            native.busy || !native.settings || !native.settings.notifications
                          }
                          aria-label={uiText('settings.play_a')}
                          onCheckedChange={(notificationSound) =>
                            void native.save({ notificationSound }).catch(() => {})
                          }
                        />
                      </SettingRow>
                    </section>
                  ) : (
                    <BrowserNotificationSettings ownerId={account.user.id} />
                  )}
                  <QuietHours />
                </section>
                <section
                  className="settings-category"
                  aria-labelledby={`${id}-models`}
                  hidden={section !== 'models'}
                >
                  <h2 id={`${id}-models`} tabIndex={-1}>
                    {uiText('common.models')}
                  </h2>
                  <ModelSettings />
                </section>
                <section
                  className="settings-category"
                  aria-labelledby={`${id}-voice`}
                  hidden={section !== 'voice'}
                >
                  <h2 id={`${id}-voice`} tabIndex={-1}>
                    {uiText('settings.voice')}
                  </h2>
                  <VoiceSettings onBusyChange={setVoiceBusy} />
                </section>
                <section
                  className="settings-category settings-memory"
                  aria-labelledby={`${id}-memory`}
                  hidden={section !== 'memory'}
                >
                  <Memory
                    headingId={`${id}-memory`}
                    onDone={() => requestExit(() => onOpenChange(false))}
                    onOpenSource={source}
                    initialView={
                      memorySourceView.current?.ownerId === account.user.id
                        ? memorySourceView.current.view
                        : undefined
                    }
                    onOpenSkills={() => {
                      onSection('Skills');
                      setSkillImport((count) => count + 1);
                    }}
                  />
                </section>
                <section
                  className="settings-category settings-memory"
                  aria-labelledby={`${id}-skills`}
                  hidden={section !== 'skills'}
                >
                  <h2 id={`${id}-skills`} tabIndex={-1}>
                    {uiText('common.skills')}
                  </h2>
                  <Memory
                    section="skills"
                    importRequest={skillImport}
                    onDone={() => requestExit(() => onOpenChange(false))}
                  />
                </section>
                <section
                  className="settings-category"
                  aria-labelledby={`${id}-computer`}
                  hidden={section !== 'computer'}
                >
                  <h2 id={`${id}-computer`} tabIndex={-1}>
                    {uiText('common.computer')}
                  </h2>
                  <PrivateBrowserSettings />
                  <ComputerUseSettings />
                  <ChromeBrowserSettings />
                  <EgoBrowserSettings />
                  <CliToolsSettings />
                </section>
                {pagesVisited && (
                  <Suspense fallback={null}>
                    {(['usage', 'vault'] as const).map((page) => (
                      <section
                        key={page}
                        className="settings-category settings-page"
                        aria-labelledby={`${id}-${page}`}
                        hidden={section !== page}
                      >
                        {page === 'usage' ? (
                          <Usage hidden={section !== 'usage'} titleId={`${id}-usage`} />
                        ) : (
                          <>
                            <h2 id={`${id}-vault`} tabIndex={-1}>
                              {uiText('section.vault')}
                            </h2>
                            <Vault hidden={section !== 'vault'} />
                          </>
                        )}
                      </section>
                    ))}
                  </Suspense>
                )}
                <section
                  className="settings-category"
                  aria-labelledby={`${id}-devices`}
                  hidden={section !== 'devices'}
                >
                  <h2 id={`${id}-devices`} tabIndex={-1}>
                    {uiText('section.devices')}
                  </h2>
                  <DevicesSettings shown={section === 'devices'} />
                </section>
                <section
                  className="settings-category settings-privacy"
                  aria-labelledby={`${id}-privacy`}
                  hidden={section !== 'privacy'}
                >
                  <h2 id={`${id}-privacy`} tabIndex={-1}>
                    {uiText('settings.privacy')}
                  </h2>
                  <DataSharing
                    className="settings-data-sharing"
                    usage={account.usageData}
                    traces={account.traces}
                  />
                  <section className="account-region">
                    <SettingRow
                      label={uiText('settings.share')}
                      description={uiText('settings.this_2')}
                    >
                      <Switch
                        checked={account.usageData}
                        disabled={account.saving}
                        aria-label={uiText('settings.share')}
                        onCheckedChange={(usageData) => {
                          setPrivacyError('');
                          void account.onUsageData(usageData).catch((cause) => {
                            if (active.current) setPrivacyError(errorMessage(cause));
                          });
                        }}
                      />
                    </SettingRow>
                  </section>
                  {account.traces !== undefined && (
                    <section className="account-region">
                      <SettingRow
                        label={uiText('settings.keep')}
                        description={uiText('settings.developer')}
                      >
                        <Switch
                          checked={account.traces}
                          disabled={account.saving}
                          aria-label={uiText('settings.keep')}
                          onCheckedChange={(traces) => {
                            setPrivacyError('');
                            void account.onTraces(traces).catch((cause) => {
                              if (active.current) setPrivacyError(errorMessage(cause));
                            });
                          }}
                        />
                      </SettingRow>
                    </section>
                  )}
                  <ApprovalCheckSettings />
                  <CommandsSettings />
                  <LocalFilesSettings />
                  {desktopRuntimeAvailable() && <BackupSettings />}
                  {desktopRuntimeAvailable() && (
                    <section className="account-region">
                      <SettingRow
                        label={uiText('settings.remove')}
                        description={uiText('settings.erase')}
                      >
                        <Button
                          variant="destructive"
                          disabled={busy}
                          onClick={() =>
                            requestExit(() => {
                              setRemoving(true);
                              setPrivacyError('');
                              void removeDesktopData()
                                .catch((cause) => {
                                  if (active.current) setPrivacyError(errorMessage(cause));
                                })
                                .finally(() => {
                                  if (active.current) setRemoving(false);
                                });
                            })
                          }
                        >
                          {uiText('settings.remove')}
                        </Button>
                      </SettingRow>
                    </section>
                  )}
                  {privacyError && <Notice>{privacyError}</Notice>}
                </section>
              </div>
            </div>
            {(footerChanges.length > 0 || error) && (
              <footer className="settings-save-bar">
                <div>
                  {error ? (
                    <p className="settings-save-error" role="alert">
                      {error}
                    </p>
                  ) : (
                    <Button
                      variant="ghost"
                      size="sm"
                      onClick={() => {
                        exitAction.current = null;
                        setLeaving(false);
                        setReview(true);
                      }}
                    >
                      {uiText('settings.unsaved', { count: footerChanges.length })}
                    </Button>
                  )}
                </div>
                {footerChanges.length > 0 && (
                  <div className="settings-save-actions">
                    <Button variant="ghost" disabled={busy} onClick={() => discardAll(false)}>
                      {uiText('common.discard')}
                    </Button>
                    <Button disabled={busy} onClick={() => void saveAll(false)}>
                      {saving ? uiText('common.saving') : uiText('common.save_4')}
                    </Button>
                  </div>
                )}
              </footer>
            )}
          </div>
          <Dialog
            open={open && review}
            onOpenChange={(next) => {
              if (!saving) {
                setReview(next);
                if (!next) exitAction.current = null;
                setLeaving(false);
              }
            }}
          >
            <DialogContent className="settings-review-dialog" initialFocus={reviewTitle}>
              <DialogTitle ref={reviewTitle} tabIndex={-1}>
                {leaving ? uiText('settings.save') : uiText('common.unsaved')}
              </DialogTitle>
              <DialogDescription>
                {leaving ? uiText('settings.review') : uiText('settings.these')}
              </DialogDescription>
              <dl className="settings-change-list">
                {(leaving ? changes : footerChanges).map((change, index) => (
                  <div key={`${change.label}-${index}`}>
                    <dt>{change.label}</dt>
                    <dd>
                      <span>{change.before || uiText('common.not_set')}</span>
                      <ArrowUpRight size={14} aria-hidden="true" />
                      <strong>{change.after || uiText('common.not_set')}</strong>
                    </dd>
                  </div>
                ))}
              </dl>
              {error && <Notice>{error}</Notice>}
              <div className="dialog-actions">
                <Button
                  variant="ghost"
                  disabled={busy}
                  onClick={() => {
                    setReview(false);
                    exitAction.current = null;
                    setLeaving(false);
                  }}
                >
                  {uiText('common.keep_3')}
                </Button>
                <Button variant="secondary" disabled={busy} onClick={() => discardAll(leaving)}>
                  {uiText('common.discard')}
                </Button>
                <Button disabled={busy} onClick={() => void saveAll(leaving)}>
                  {saving
                    ? uiText('common.saving')
                    : leaving
                      ? uiText('settings.save_2')
                      : uiText('common.save_4')}
                </Button>
              </div>
            </DialogContent>
          </Dialog>
        </DialogContent>
      </Dialog>
    </SettingsDraftContext.Provider>
  );
}
