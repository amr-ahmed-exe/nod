import { useEffect, useRef, useState } from 'react';
import { createRoot } from 'react-dom/client';
import { SetupProgress } from '../../src/web/components/setup-progress';
import { PasswordInput } from '../../src/web/components/password-input';
import { Welcome, WelcomeNote } from '../../src/web/pages/onboarding/steps/welcome';
import { OnboardingFrame } from '../../src/web/pages/onboarding/frame';
import type { StartupStage } from '../../src/shared/desktop-startup';
import { initializeFocusVisibility } from '../../src/web/lib/focus';
import { interfaceReady, uiText, useInterfaceLanguage } from '../../src/web/lib/chat-language';
import {
  normalizeThemeName,
  type AccountTheme as ThemeMode,
  type ThemeName as ResolvedTheme,
} from '../../src/shared/account';
import { DesktopResizeEdges, DesktopTitlebar } from '../../src/web/components/desktop-toolbar';
import { StartupFeedback, type StartupFeedbackDesktop } from './feedback';
import '../../src/web/theme.css';
import '../../src/web/scrollbar.css';
import '../../src/web/components/motion.css';
import '../../src/web/components/setup-progress.css';
import '../../src/web/components/controls.css';
import '../../src/web/components/dialog.css';
import '../../src/web/components/data-sharing.css';
import '../../src/web/pages/onboarding/onboarding.css';
import '../../src/web/pages/onboarding/steps/welcome.css';

type RuntimeStatus = {
  phase?: string;
  stage?: StartupStage;
  message?: string;
  error?: string;
  details?: string;
  progress?: number;
  secondsLeft?: number;
  needsWsl?: boolean;
  needsStorage?: boolean;
  needsComputerReset?: boolean;
  needsRuntimeArchive?: boolean;
  needsServerConnection?: boolean;
  restartRequired?: boolean;
  unsupported?: boolean;
};

type Status = RuntimeStatus & {
  remote?: boolean;
  engineReady?: boolean;
  windowError?: string;
  unlockingKeys?: boolean;
  platform?: string;
  runtime?: RuntimeStatus;
};

type Preferences = {
  theme: ThemeMode;
  resolvedTheme?: ResolvedTheme;
};

type WelcomeChoice = { continued: boolean };

type Desktop = StartupFeedbackDesktop & {
  ready?(): Promise<void>;
  getSettings(): Promise<{ welcome?: WelcomeChoice }>;
  saveSettings(change: { welcome: WelcomeChoice }): Promise<{ welcome?: WelcomeChoice }>;
  beginOnboarding(): Promise<Status>;
  status(): Promise<Status>;
  getPreferences(): Promise<Preferences>;
  getConnection(): Promise<{ url: string }>;
  saveConnection(connection: { url: string; token: string } | null): Promise<void>;
  openConnectionSettings(): Promise<void>;
  closeConnectionSettings(): Promise<void>;
  continueOnboarding(): Promise<void>;
  prepare(options?: { retry: boolean }): Promise<Status>;
  warmup?(): Promise<void>;
  installWsl(): Promise<Status>;
  chooseComputerDirectory(): Promise<Status>;
  resetComputer(): Promise<Status>;
  showStartupLog(): Promise<void>;
  importRuntime(): Promise<Status | undefined>;
  onStatus(listener: (status: Status) => void): (() => void) | undefined;
  onPreferences(listener: (preferences: Preferences) => void): (() => void) | undefined;
};

function startupMessage(stage?: StartupStage) {
  if (stage === 'ready') return uiText('startup.getting_ready');
  if (stage === 'storage') return uiText('startup.preparing_database');
  if (stage === 'workspace') return uiText('startup.preparing_workspace');
  if (stage === 'browser') return uiText('startup.preparing_browser');
  return uiText('startup.starting_computer');
}

const desktop = (window as Window & { nodDesktop?: Desktop }).nodDesktop;
const parameters = new URLSearchParams(location.search);
const firstSetup = parameters.get('firstSetup') === 'true';
document.documentElement.dataset.theme = window.matchMedia?.('(prefers-color-scheme: dark)').matches
  ? 'dark'
  : 'light';

function applyPreferences(value: Preferences) {
  const explicit = normalizeThemeName(value.theme);
  const resolved: ResolvedTheme =
    value.theme === 'system'
      ? (normalizeThemeName(value.resolvedTheme) ??
        (matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light'))
      : (explicit ?? (matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light'));
  document.documentElement.dataset.theme = resolved;
  document.documentElement.style.colorScheme = resolved === 'light' ? 'light' : 'dark';
}

function OnboardingSetup() {
  useInterfaceLanguage();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const pending = useRef(false);
  useEffect(() => {
    if (!desktop) return;
    let active = true;
    void desktop
      .getPreferences()
      .then((value) => {
        if (active) applyPreferences(value);
      })
      .catch(() => {});
    const unsubscribe = desktop.onPreferences(applyPreferences);
    return () => {
      active = false;
      unsubscribe?.();
    };
  }, []);
  async function run(action: () => Promise<void>) {
    if (pending.current) return;
    pending.current = true;
    setBusy(true);
    setError('');
    try {
      await action();
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : uiText('startup.open_failed'));
    } finally {
      pending.current = false;
      setBusy(false);
    }
  }
  return (
    <>
      <>
        <DesktopTitlebar />
        <DesktopResizeEdges />
      </>
      <OnboardingFrame
        step="welcome"
        footer={
          <div className="setup-entry-actions">
            <button
              className="server-entry"
              type="button"
              disabled={busy || !desktop}
              onClick={() => void run(() => desktop!.closeConnectionSettings())}
            >
              {uiText('startup.back_to_nod')}
            </button>
            <button
              className="server-entry"
              type="button"
              disabled={busy || !desktop}
              onClick={() => void run(() => desktop!.openConnectionSettings())}
            >
              {parameters.get('remote') === 'true'
                ? uiText('startup.change_server')
                : uiText('startup.connect_server')}
            </button>
          </div>
        }
      >
        <div className="ob-screen" inert={busy || !desktop} aria-busy={busy}>
          <Welcome
            arrived="forward"
            local={parameters.get('remote') !== 'true'}
            actionLabel={uiText('startup.continue_setup')}
            onNext={() => {
              if (desktop) void run(() => desktop.continueOnboarding());
            }}
            onBack={() => {
              if (desktop) void run(() => desktop.closeConnectionSettings());
            }}
          />
        </div>
        {error && (
          <p className="ob-native-error" role="alert">
            {error}
          </p>
        )}
      </OnboardingFrame>
    </>
  );
}

function ConnectionSetup() {
  useInterfaceLanguage();
  const [url, setUrl] = useState('');
  const [token, setToken] = useState('');
  const [connected, setConnected] = useState(false);
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const pending = useRef(false);
  useEffect(() => {
    if (!desktop) return;
    let active = true;
    void Promise.all([desktop.getConnection(), desktop.getPreferences()])
      .then(([connection, preferences]) => {
        if (!active) return;
        setUrl(connection.url);
        setConnected(Boolean(connection.url));
        applyPreferences(preferences);
      })
      .catch(() => {
        if (active) setError(uiText('startup.connection_unreadable'));
      })
      .finally(() => {
        if (active) setLoading(false);
      });
    return () => {
      active = false;
    };
  }, []);
  async function connect(local = false) {
    if (!desktop || pending.current) return;
    pending.current = true;
    setBusy(true);
    setError('');
    try {
      await desktop.saveConnection(local ? null : { url, token });
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : uiText('startup.connection_unsaved'));
    } finally {
      pending.current = false;
      setBusy(false);
    }
  }
  return (
    <>
      <>
        <DesktopTitlebar />
        <DesktopResizeEdges />
      </>
      <main className="server-setup">
        <form
          className="server-form"
          onSubmit={(event) => {
            event.preventDefault();
            void connect();
          }}
        >
          <h1>{uiText('startup.server_title')}</h1>
          <p>{uiText('startup.server_lead')}</p>
          <label htmlFor="server-address">{uiText('common.server')}</label>
          <input
            id="server-address"
            type="url"
            placeholder="https://nod.example.com"
            value={url}
            onChange={(event) => setUrl(event.target.value)}
            autoComplete="url"
            spellCheck={false}
            required
            disabled={busy || loading}
          />
          <label htmlFor="server-token">{uiText('startup.token')}</label>
          <PasswordInput
            id="server-token"
            revealLabel={uiText('startup.token_name')}
            type="password"
            value={token}
            onChange={(event) => setToken(event.target.value)}
            autoComplete="off"
            spellCheck={false}
            required
            disabled={busy || loading}
            aria-describedby="server-token-help"
          />
          <p id="server-token-help" className="server-help">
            {uiText('startup.token_help')}
          </p>
          {error && (
            <p className="server-error" role="alert">
              {error}
            </p>
          )}
          <button className="server-connect" type="submit" disabled={busy || loading}>
            {busy ? uiText('common.connecting') : uiText('startup.connect_restart')}
          </button>
          <p className="server-help">{uiText('startup.kept')}</p>
          <div className="server-actions">
            <button
              type="button"
              disabled={busy}
              onClick={() => void desktop?.closeConnectionSettings()}
            >
              {uiText('common.back')}
            </button>
            {connected && (
              <button type="button" disabled={busy || loading} onClick={() => void connect(true)}>
                {uiText('startup.use_computer')}
              </button>
            )}
          </div>
        </form>
      </main>
    </>
  );
}
function Startup() {
  useInterfaceLanguage();
  const [status, setStatus] = useState<Status>(() =>
    !desktop
      ? { phase: 'error', error: uiText('startup.open_to_finish') }
      : parameters.has('unlocking')
        ? { phase: 'starting', unlockingKeys: true, platform: parameters.get('unlocking')! }
        : { phase: 'preparing' },
  );
  const [recovering, setRecovering] = useState(false);
  const [reportError, setReportError] = useState('');
  const [settingsError, setSettingsError] = useState('');
  const [welcome, setWelcome] = useState<WelcomeChoice | null>(null);
  const recoveryPending = useRef(false);

  useEffect(() => {
    if (!desktop) return;
    let active = true;
    let receivedStatus = false;
    const stopStatus = desktop.onStatus((value) => {
      receivedStatus = true;
      if (active) setStatus(value);
    });
    const stopPreferences = desktop.onPreferences(applyPreferences);
    void desktop.status().then(
      (value) => {
        if (active && !receivedStatus) setStatus(value);
      },
      () => {
        if (active && !receivedStatus)
          setStatus({ phase: 'error', error: uiText('startup.start_failed') });
      },
    );
    void Promise.all([desktop.getPreferences(), desktop.getSettings()])
      .then(([preferences, settings]) => {
        if (!active) return;
        applyPreferences(preferences);
        if (firstSetup) setWelcome({ continued: settings.welcome?.continued === true });
      })
      .catch(() => {
        if (active) setSettingsError(uiText('startup.settings_unreadable'));
      });
    return () => {
      active = false;
      stopStatus?.();
      stopPreferences?.();
    };
  }, []);

  async function run(action: () => Promise<Status | void>) {
    if (recoveryPending.current) return;
    recoveryPending.current = true;
    setRecovering(true);
    try {
      const value = await action();
      if (value) setStatus(value);
    } catch (cause) {
      setStatus((previous) => ({
        ...previous,
        phase: 'error',
        unlockingKeys: false,
        error: cause instanceof Error ? cause.message : uiText('startup.start_failed'),
      }));
    } finally {
      recoveryPending.current = false;
      setRecovering(false);
    }
  }

  if (status.phase === 'updating')
    return (
      <>
        <>
          <DesktopTitlebar />
          <DesktopResizeEdges />
        </>
        <SetupProgress
          local={!status.remote}
          title={uiText('common.updating')}
          description={uiText('startup.reopens')}
        />
      </>
    );

  if (firstSetup && welcome && !welcome.continued)
    return (
      <>
        <>
          <DesktopTitlebar />
          <DesktopResizeEdges />
        </>
        <OnboardingFrame
          step="welcome"
          footer={
            <>
              <button
                className="server-entry"
                type="button"
                onClick={() => void desktop?.openConnectionSettings()}
              >
                {uiText('startup.connect_server')}
              </button>
              <WelcomeNote />
            </>
          }
        >
          <div className="ob-screen" inert={recovering} aria-busy={recovering}>
            <Welcome
              local
              note={false}
              arrived="forward"
              onBack={() => {}}
              onNext={() =>
                void run(async () => {
                  const value = await desktop?.beginOnboarding();
                  setWelcome({ continued: true });
                  return value;
                })
              }
            />
          </div>
        </OnboardingFrame>
      </>
    );

  const runtime = status.runtime;
  const failure: RuntimeStatus | undefined = settingsError
    ? { phase: 'error', error: settingsError }
    : status.windowError
      ? { phase: 'error', error: status.windowError }
      : status.phase === 'error' || status.error
        ? status
        : runtime?.phase === 'error'
          ? runtime
          : undefined;
  const active =
    runtime && runtime.phase !== 'ready' && !['starting', 'ready'].includes(status.phase || '')
      ? runtime
      : status;
  const unlocking = status.unlockingKeys && !failure;
  const working = recovering;
  const localUnsupported = Boolean(failure?.unsupported || runtime?.unsupported);
  const error =
    !working && failure
      ? failure.error || failure.message || uiText('startup.start_failed')
      : undefined;
  const progress =
    !failure &&
    !unlocking &&
    Number.isFinite(active.progress) &&
    active.progress! >= 0 &&
    active.progress! <= 1
      ? active.progress
      : undefined;
  const description = unlocking
    ? status.platform === 'darwin'
      ? uiText('startup.keychain')
      : uiText('startup.secure_storage')
    : working
      ? firstSetup
        ? uiText('startup.preparing')
        : uiText('startup.opening')
      : error
        ? localUnsupported
          ? uiText('startup.linux_server')
          : uiText('startup.progress_saved')
        : active.message || (firstSetup ? uiText('startup.preparing') : uiText('startup.opening'));

  const retry = () =>
    run(async () => {
      if (!desktop) return;
      if (failure?.needsServerConnection) {
        await desktop.openConnectionSettings();
        return;
      }
      if (settingsError || (firstSetup && !welcome)) {
        const [preferences, settings] = await Promise.all([
          desktop.getPreferences(),
          desktop.getSettings(),
        ]);
        applyPreferences(preferences);
        if (firstSetup) setWelcome({ continued: settings.welcome?.continued === true });
        setSettingsError('');
      }
      return desktop.prepare({ retry: true });
    });

  const wslSetupNeeded = Boolean(failure && (failure.needsWsl || runtime?.needsWsl));
  const restartNeeded = Boolean(failure?.restartRequired || runtime?.restartRequired);
  const setupTitle = error
    ? restartNeeded
      ? uiText('startup.restart_windows')
      : localUnsupported
        ? uiText('startup.connect_nod')
        : wslSetupNeeded
          ? uiText('startup.install_wsl2')
          : uiText('startup.retry_needed')
    : status.remote
      ? uiText('startup.connecting_server')
      : active.message || startupMessage(active.stage);

  return (
    <>
      <>
        <DesktopTitlebar />
        <DesktopResizeEdges />
      </>
      <SetupProgress
        local={!status.remote}
        footer={
          <button
            className="server-entry"
            type="button"
            onClick={() => void desktop?.openConnectionSettings()}
          >
            {uiText('startup.connect_server')}
          </button>
        }
        title={setupTitle}
        description={unlocking || error ? description : undefined}
        error={error}
        details={error ? failure?.details : undefined}
        progress={progress}
        secondsLeft={progress === undefined ? undefined : active.secondsLeft}
      >
        {failure && desktop && (
          <div className="recovery-actions">
            {wslSetupNeeded && !restartNeeded && (
              <button
                type="button"
                disabled={working}
                onClick={() => void run(() => desktop.installWsl())}
              >
                {working ? uiText('startup.installing_wsl') : uiText('startup.install_wsl')}
              </button>
            )}
            <button type="button" disabled={working} onClick={() => void retry()}>
              {working
                ? uiText('common.connecting')
                : failure.needsServerConnection
                  ? uiText('startup.connect_server')
                  : restartNeeded
                    ? uiText('common.check_2')
                    : wslSetupNeeded
                      ? uiText('startup.already_installed')
                      : uiText('common.try')}
            </button>
            {!failure.needsServerConnection && !localUnsupported && (
              <button
                type="button"
                disabled={working}
                onClick={() => {
                  setReportError('');
                  void desktop
                    .openStartupFeedback()
                    .catch((cause) =>
                      setReportError(
                        cause instanceof Error ? cause.message : uiText('startup.report_failed'),
                      ),
                    );
                }}
              >
                {uiText('common.report')}
              </button>
            )}
            <button
              type="button"
              disabled={working}
              onClick={() => void run(() => desktop.showStartupLog())}
            >
              {uiText('startup.show_log')}
            </button>
            {(failure.needsStorage || runtime?.needsStorage) && (
              <button
                type="button"
                disabled={working}
                onClick={() => void run(() => desktop.chooseComputerDirectory())}
              >
                {uiText('common.choose_4')}
              </button>
            )}
            {runtime?.needsComputerReset && (
              <button
                type="button"
                disabled={working}
                onClick={() => void run(() => desktop.resetComputer())}
              >
                {uiText('startup.reset_computer')}
              </button>
            )}
            {(failure.needsRuntimeArchive || runtime?.needsRuntimeArchive) && (
              <button
                type="button"
                disabled={working}
                onClick={() =>
                  void run(async () => {
                    const result = await desktop.importRuntime();
                    return result?.runtime?.phase === 'ready' ? desktop.prepare() : result;
                  })
                }
              >
                {uiText('startup.runtime_file')}
              </button>
            )}
          </div>
        )}
        {reportError && (
          <p className="ob-native-error" role="alert">
            {reportError}
          </p>
        )}
      </SetupProgress>
    </>
  );
}

function Setup() {
  const [feedbackOpen, setFeedbackOpen] = useState(false);
  useEffect(() => {
    void desktop?.ready?.();
    return desktop?.onStartupFeedback?.(() => setFeedbackOpen(true));
  }, []);
  const page =
    parameters.get('server') === 'true' ? (
      <ConnectionSetup />
    ) : parameters.get('onboarding') === 'true' ? (
      <OnboardingSetup />
    ) : (
      <Startup />
    );
  return (
    <>
      {page}
      {feedbackOpen && desktop && (
        <StartupFeedback desktop={desktop} onClose={() => setFeedbackOpen(false)} />
      )}
    </>
  );
}

initializeFocusVisibility();
void interfaceReady.then(() => createRoot(document.getElementById('root')!).render(<Setup />));
