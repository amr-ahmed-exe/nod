import {
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type FormEvent,
  type ReactNode,
} from 'react';
import {
  Check,
  ChevronDown,
  ChevronLeft,
  ChevronRight,
  LoaderCircle,
} from '../../../components/icons';
import type {
  ModelConnection,
  ModelProvider,
  ModelsResponse,
  SignInModelProvider,
} from '../../../../shared/models';
import { describeModelFailure } from '../../../lib/model-quota';
import { modelKeyError } from '../../../lib/model-keys';
import {
  modelProviderInfo,
  modelProviderNames,
  modelProviders,
  modelSource,
  usesServerAddress,
} from '../../../../shared/models';
import { Button, Input, Notice, SearchField } from '../../../components/ui';
import {
  CloudKeyFields,
  ModelKeyHelp,
  ModelPicker,
  ModelProviderLogo,
} from '../../../components/models';
import {
  keyConnection,
  keySettingsReady,
  localServerAddress,
  modelReady,
  usableConnections,
  modelSelection,
  noKeySettings,
  offersModelSignIn,
  recommendedModel,
  useModelSignIn,
  useModels,
  type KeySettings,
} from '../../../hooks/use-models';
import { analyticsForCurrentSession } from '../../../lib/analytics';
import { ApiError, api, errorMessage } from '../../../lib/api';
import { pageDataCache } from '../../../lib/page-data-cache';
import type { StepProps } from '..';
import { Rise } from '../../../components/motion';
import { Bubble, Footer, Messages, useReveal, type RevealStep } from '../motion';
import { useOnboardingText } from '../text';
import { BrowserSignIn } from '../../../components/browser-sign-in';

const sequence: RevealStep[] = [{ typing: 450 }, { wait: 200 }, { wait: 300 }];

const providers = modelProviders
  .filter((provider) => provider !== 'opencode-cli')
  .map((provider) => ({
    provider,
    name: modelProviderNames[provider],
    common: modelProviderInfo[provider].common,
  }));

const common = providers.filter((item) => item.common);

const placeholders: Partial<Record<ModelProvider, string>> = {
  openai: 'sk-…',
  anthropic: 'sk-ant-…',
  openrouter: 'sk-or-…',
};

const depth = { list: 0, setup: 1, done: 2 } as const;

const checkWaitMs = 20_000;

type View = keyof typeof depth;

function ownerChooses(source: ModelConnection) {
  return (
    ['amazon-bedrock', 'compatible', 'bifrost'].includes(source.provider) &&
    source.models.length > 1
  );
}

function recommended(source: ModelConnection) {
  return ownerChooses(source) ? undefined : recommendedModel(source);
}

function useConnect() {
  const t = useOnboardingText();
  const models = useModels();
  const [fresh, setFresh] = useState<string>();
  const [another, setAnother] = useState(false);
  const flow = useModelSignIn(models, (provider) => {
    const latest = pageDataCache
      .getSnapshot<ModelsResponse>('/api/models')
      .data?.connections.filter((item) => item.provider === provider)
      .at(-1);
    setAnother(false);
    setFresh(latest?.id);
  });
  const [checking, setChecking] = useState(false);
  const [keyError, setKeyError] = useState('');
  const submitting = useRef(false);
  const data = models.data;
  const connections = data?.connections ?? [];
  const selected = connections.find((item) => item.id === data?.selection?.connectionId);
  const usable = usableConnections(connections);
  const shown = another
    ? undefined
    : (usable.find((item) => item.id === fresh) ??
      usable.find((item) => item.id === selected?.id) ??
      usable[0]);
  const ready = modelReady(data) && selected?.id === shown?.id;
  const recommendation = shown?.status === 'connected' ? recommended(shown) : undefined;
  const signingIn = !!flow.signIn || flow.pending;
  const current = selected && selected.id === shown?.id;
  const issue = current ? data?.selectionIssue : undefined;
  const alternative = issue ? data?.selectionAlternative : undefined;
  const choice = data?.selection ? `${data.selection.connectionId}:${data.selection.modelId}` : '';
  const verifying = Boolean(current && data?.selectionChecking && !issue);
  const [waited, setWaited] = useState('');

  useEffect(() => {
    if (!verifying) return;
    const timer = setTimeout(() => setWaited(choice), checkWaitMs);
    return () => clearTimeout(timer);
  }, [verifying, choice]);

  useEffect(() => {
    if (!shown || !recommendation || ready || models.busy || models.error || signingIn || checking)
      return;
    void models.change('/api/models/selection', 'PUT', modelSelection(shown, recommendation.id));
  }, [shown, recommendation, ready, models.busy, models.error, signingIn, checking]);

  function clearError() {
    setKeyError('');
    models.setError('');
  }

  async function save(provider: ModelProvider, key: string, settings = noKeySettings, url = '') {
    if (submitting.current) return false;
    const value = key.trim();
    const endpoint = usesServerAddress(provider);
    if (endpoint && !url.trim()) return (setKeyError(t('brain.enter_address')), false);
    if (!keySettingsReady(provider, settings)) return (setKeyError(t('brain.fill_fields')), false);
    if (!endpoint && !value) return (setKeyError(t('brain.paste_key')), false);
    const formatError = modelKeyError(provider, value);
    if (formatError) return (setKeyError(formatError), false);
    clearError();
    submitting.current = true;
    setChecking(true);
    try {
      const result = await api<ModelsResponse>(
        endpoint ? '/api/models/endpoints' : '/api/models/keys',
        {
          method: 'POST',
          body: JSON.stringify(
            endpoint
              ? { url: url.trim(), key: value, provider }
              : keyConnection(provider, value, settings),
          ),
        },
      );
      models.update(() => result);
      models.setWorkspaces([]);
      setAnother(false);
      setFresh(result.connections.at(-1)?.id);
      return true;
    } catch (cause) {
      setKeyError(cause instanceof ApiError ? errorMessage(cause) : t('brain.connect_failed'));
      if (cause instanceof ApiError && cause.workspaces) models.setWorkspaces(cause.workspaces);
      return false;
    } finally {
      submitting.current = false;
      setChecking(false);
    }
  }

  function signIn(provider: SignInModelProvider) {
    setKeyError('');
    void flow.connect(provider);
  }

  return {
    models,
    flow,
    data,
    shown,
    ready,
    recommendation,
    signingIn,
    issue,
    alternative,
    verifying: verifying && waited !== choice,
    locked: models.busy || checking || flow.pending,
    checking,
    keyError,
    expired: connections.find((item) => item.status === 'reconnect'),
    clearError,
    save,
    signIn,
    addAnother: () => {
      models.setError('');
      setAnother(true);
    },
    existing: (provider: ModelProvider) => usable.find((item) => item.provider === provider),
    open: (id: string) => {
      models.setError('');
      setAnother(false);
      setFresh(id);
    },
    keepCurrent: another && usable.length > 0 ? () => setAnother(false) : undefined,
  };
}

type Connect = ReturnType<typeof useConnect>;

function Logo({ provider, size = 20 }: { provider: ModelProvider; size?: number }) {
  return <ModelProviderLogo provider={provider} size={size} />;
}

function Problem({ children }: { children?: string }) {
  return children ? (
    <p className="ob-brain-error" role="alert" data-analytics-private>
      {children}
    </p>
  ) : null;
}

function Spinner() {
  return (
    <span className="ob-brain-icon">
      <LoaderCircle size={18} className="spin" aria-hidden="true" />
    </span>
  );
}

function ConnectButton({
  checking,
  saved = false,
  disabled = false,
}: {
  checking: boolean;
  saved?: boolean;
  disabled?: boolean;
}) {
  const t = useOnboardingText();
  return (
    <Button type="submit" variant="outline" disabled={checking || disabled}>
      {checking && <LoaderCircle size={16} className="spin" aria-hidden="true" />}
      {t(
        checking
          ? saved
            ? 'brain.saving'
            : 'brain.connecting'
          : saved
            ? 'brain.save_key'
            : 'brain.connect',
      )}
    </Button>
  );
}

function Waiting({ c }: { c: Connect }) {
  const t = useOnboardingText();
  const cancel = (
    <Button variant="ghost" size="sm" disabled={c.locked} onClick={() => void c.flow.cancel()}>
      {t('cancel')}
    </Button>
  );
  return (
    <div className="ob-brain-status">
      <Spinner />
      {c.flow.signIn?.url ? (
        <BrowserSignIn flow={c.flow} disabled={c.models.busy}>
          {cancel}
        </BrowserSignIn>
      ) : (
        <>
          <p className="ob-brain-wait">{t('brain.waiting')}</p>
          {cancel}
        </>
      )}
      <Problem>{c.models.error}</Problem>
    </div>
  );
}

function KeyForm({
  c,
  provider,
  autoFocus,
}: {
  c: Connect;
  provider: ModelProvider;
  autoFocus?: boolean;
}) {
  const t = useOnboardingText();
  const [key, setKey] = useState('');
  const [keyTouched, setKeyTouched] = useState(false);
  const [settings, setSettings] = useState<KeySettings>(noKeySettings);
  const { setWorkspaces } = c.models;
  useEffect(() => {
    setKey('');
    setKeyTouched(false);
    setSettings(noKeySettings);
    setWorkspaces([]);
  }, [provider, setWorkspaces]);
  const id = `ob-brain-key-${provider}`;
  const formatError = key ? modelKeyError(provider, key) : undefined;
  const error = c.keyError || (keyTouched ? formatError : undefined);
  async function submit(event: FormEvent) {
    event.preventDefault();
    if (await c.save(provider, key, settings)) {
      setKey('');
      setSettings(noKeySettings);
    }
  }
  return (
    <form className="ob-brain-form" onSubmit={(event) => void submit(event)} noValidate>
      <CloudKeyFields
        provider={provider}
        value={settings}
        workspaces={c.models.workspaces}
        showWorkspace={Boolean(c.keyError && !formatError)}
        onChange={(next) => {
          setSettings(next);
          c.clearError();
        }}
        disabled={c.checking}
      />
      <label className="ob-brain-label" htmlFor={id}>
        {t('brain.api_key')}
      </label>
      <div className="ob-brain-row">
        <Input
          id={id}
          type="password"
          autoComplete="off"
          spellCheck={false}
          maxLength={32000}
          placeholder={placeholders[provider]}
          autoFocus={
            autoFocus &&
            !['amazon-bedrock', 'azure', 'cloudflare-workers-ai', 'cloudflare-ai-gateway'].includes(
              provider,
            )
          }
          value={key}
          disabled={c.checking}
          aria-invalid={!!error}
          aria-describedby={error ? `${id}-error` : undefined}
          data-analytics-private
          onBlur={() => setKeyTouched(true)}
          onPaste={() => setKeyTouched(true)}
          onChange={(event) => {
            setKey(event.target.value);
            setSettings((current) => ({ ...current, workspaceId: '' }));
            setWorkspaces([]);
            c.clearError();
          }}
        />
        <ConnectButton
          checking={c.checking}
          saved={modelProviderInfo[provider].catalog === 'bundled'}
          disabled={
            !!formatError || (c.models.workspaces.length > 0 && !settings.workspaceId.trim())
          }
        />
      </div>
      {error && (
        <div id={`${id}-error`}>
          <Problem>{error}</Problem>
        </div>
      )}
      <ModelKeyHelp provider={provider} className="ob-brain-note" />
    </form>
  );
}

function ServerForm({ c, provider }: { c: Connect; provider: 'compatible' | 'bifrost' }) {
  const t = useOnboardingText();
  const [url, setUrl] = useState(provider === 'compatible' ? localServerAddress : '');
  const [key, setKey] = useState('');
  return (
    <form
      className="ob-brain-form"
      noValidate
      onSubmit={(event) => {
        event.preventDefault();
        void c.save(provider, key, noKeySettings, url).then((saved) => saved && setKey(''));
      }}
    >
      <label className="ob-brain-label" htmlFor="ob-brain-url">
        {t('brain.server_address')}
      </label>
      <Input
        id="ob-brain-url"
        type="url"
        autoComplete="off"
        spellCheck={false}
        maxLength={2000}
        placeholder={provider === 'compatible' ? localServerAddress : 'http://localhost:8080'}
        autoFocus
        value={url}
        disabled={c.checking}
        aria-invalid={!!c.keyError}
        aria-describedby="ob-brain-url-hint"
        data-analytics-private
        onChange={(event) => {
          setUrl(event.target.value);
          c.clearError();
        }}
      />
      <p className="ob-brain-note ob-brain-server-hint" id="ob-brain-url-hint">
        {t(provider === 'compatible' ? 'brain.compatible_hint' : 'brain.bifrost_hint')}
      </p>
      <label className="ob-brain-label" htmlFor="ob-brain-server-key">
        {t('brain.api_key')} <span className="ob-brain-optional">{t('brain.optional')}</span>
      </label>
      <div className="ob-brain-row">
        <Input
          id="ob-brain-server-key"
          type="password"
          autoComplete="off"
          spellCheck={false}
          maxLength={32000}
          value={key}
          disabled={c.checking}
          data-analytics-private
          onChange={(event) => {
            setKey(event.target.value);
            c.clearError();
          }}
        />
        <ConnectButton checking={c.checking} />
      </div>
      <Problem>{c.keyError}</Problem>
      <p className="ob-brain-note">{t('brain.small_models')}</p>
    </form>
  );
}

function SignInFirst({ c, provider }: { c: Connect; provider: SignInModelProvider }) {
  const t = useOnboardingText();
  const [key, setKey] = useState(false);
  return (
    <div className="ob-brain-signin">
      <div className="ob-brain-oauth">
        <Button disabled={c.locked} autoFocus onClick={() => c.signIn(provider)}>
          <Logo provider={provider} size={18} />
          {t(provider === 'openai' ? 'brain.sign_in_chatgpt' : 'brain.sign_in_claude')}
        </Button>
        <p className="ob-brain-note">
          {t(provider === 'openai' ? 'brain.sign_in_chatgpt_note' : 'brain.sign_in_note')}
        </p>
      </div>
      <Problem>{c.models.error}</Problem>
      {key ? (
        <div className="ob-brain-reveal">
          <KeyForm c={c} provider={provider} autoFocus />
        </div>
      ) : (
        <button
          type="button"
          className="ob-link ob-brain-quiet"
          onClick={() => {
            c.clearError();
            setKey(true);
          }}
        >
          {t('brain.use_key')}
        </button>
      )}
    </div>
  );
}

function Setup({ c, provider }: { c: Connect; provider: ModelProvider }) {
  if (c.signingIn) return <Waiting c={c} />;
  if (provider === 'compatible' || provider === 'bifrost')
    return <ServerForm c={c} provider={provider} />;
  if (offersModelSignIn(provider)) return <SignInFirst c={c} provider={provider} />;
  return <KeyForm c={c} provider={provider} autoFocus />;
}

function Alternative({ c, source }: { c: Connect; source: ModelConnection }) {
  const t = useOnboardingText();
  const model = source.models.find((item) => item.id === c.alternative?.modelId);
  if (!c.alternative || !model) return null;
  const alternative = c.alternative;
  return (
    <div className="ob-brain-alternative" data-analytics-private>
      <p className="ob-brain-note">
        {t(source.method === 'api_key' ? 'brain.answered_key' : 'brain.answered_connection', {
          model: model.name,
        })}
        {source.provider === 'google' && (
          <>
            {' '}
            {t('brain.google_before')}{' '}
            <a href="https://ai.google.dev/gemini-api/terms" target="_blank" rel="noreferrer">
              {t('brain.google_terms')}
            </a>{' '}
            {t('brain.google_after')}
          </>
        )}
      </p>
      <Button
        disabled={c.locked}
        onClick={() => {
          const capture = analyticsForCurrentSession();
          void c.models.change('/api/models/selection', 'PUT', alternative).then((saved) => {
            if (saved)
              capture('model_selected', {
                provider: source.provider in modelProviderNames ? source.provider : 'other',
                entry: 'onboarding',
                recommended: model.id === recommended(source)?.id,
                source: 'alternative',
              });
            else capture('ui_error', { area: 'models', action: 'save' });
          });
        }}
      >
        {t('brain.use_model', { model: model.name })}
      </Button>
    </div>
  );
}

function Connected({ c, onReconnect }: { c: Connect; onReconnect: () => void }) {
  const t = useOnboardingText();
  const source = c.shown!;
  const issue = c.issue;
  const saved = modelProviderInfo[source.provider]?.catalog === 'bundled';
  const choosing =
    source.status === 'connected' &&
    !c.ready &&
    (ownerChooses(source) || (!c.recommendation && source.models.length > 0));
  const missing = source.status === 'connected' && !c.ready && !c.recommendation && !choosing;
  return (
    <div className="ob-brain-connected">
      <div className="ob-brain-status">
        <span className="ob-brain-icon ob-brain-done" aria-hidden="true">
          <Check size={18} strokeWidth={2.5} />
        </span>
        <div className="ob-brain-status-text">
          <p className="ob-brain-title">
            {t(saved ? 'brain.key_saved_for' : 'brain.connected_to')}{' '}
            <span data-analytics-private>
              {usesServerAddress(source.provider) ? source.label : modelSource(source)}
            </span>
          </p>
          <p className="ob-brain-note">
            {source.status === 'loading'
              ? t('brain.load_to_continue')
              : choosing
                ? t('brain.choose_model')
                : missing
                  ? t('brain.no_models')
                  : c.verifying
                    ? t('brain.checking')
                    : issue
                      ? t('brain.choose_other')
                      : c.data?.selectionChecking
                        ? t('brain.checking_background')
                        : t('brain.will_use')}
          </p>
        </div>
      </div>
      {source.status === 'connected' && (c.ready || choosing) && (
        <div className="ob-brain-model" data-analytics-private>
          <span className="ob-brain-model-label">
            {t(choosing ? 'brain.model' : 'brain.using')}
          </span>
          <ModelPicker manageConnections={false} surface="onboarding" />
          {c.data?.selection?.connectionId === source.id &&
            c.data.selection.modelId === c.recommendation?.id && (
              <span className="model-option-recommended">{t('brain.recommended')}</span>
            )}
        </div>
      )}
      {(source.status === 'loading' || missing || c.models.error) && (
        <Button
          variant="outline"
          disabled={c.models.busy}
          onClick={() =>
            void c.models.change(`/api/models/connections/${source.id}/refresh`, 'POST')
          }
        >
          {c.models.busy && <LoaderCircle size={16} className="spin" aria-hidden="true" />}
          {t('brain.load_models')}
        </Button>
      )}
      {(source.status === 'loading' || missing) && (
        <Button variant="ghost" disabled={c.locked} onClick={onReconnect}>
          {t(
            usesServerAddress(source.provider)
              ? 'brain.change_server'
              : source.method === 'api_key'
                ? 'brain.other_key'
                : 'brain.other_account',
          )}
        </Button>
      )}
      {(() => {
        const failure = issue ? describeModelFailure(issue.reason) : undefined;
        return (
          <>
            <Problem>
              {c.models.error ||
                (failure
                  ? `${failure.title}. ${failure.guidance}`
                  : issue && t('brain.request_failed'))}
            </Problem>
            {issue && !c.models.error && (
              <details className="setup-progress-details" data-analytics-private>
                <summary>{t('brain.provider_details')}</summary>
                <pre>{failure ? failure.details : issue.reason}</pre>
              </details>
            )}
          </>
        );
      })()}
      <Alternative c={c} source={source} />
      <button type="button" className="ob-link ob-brain-another" onClick={c.addAnother}>
        {t('brain.other_provider')}
      </button>
    </div>
  );
}

function Card({
  page,
  direction,
  children,
}: {
  page: string;
  direction: 'forward' | 'back';
  children: ReactNode;
}) {
  const inner = useRef<HTMLDivElement>(null);
  const [height, setHeight] = useState<number>();
  useLayoutEffect(() => {
    const node = inner.current!;
    const observer = new ResizeObserver(() => setHeight(node.offsetHeight));
    observer.observe(node);
    setHeight(node.offsetHeight);
    return () => observer.disconnect();
  }, []);
  return (
    <div className="ob-brain-card" style={height ? { height } : undefined}>
      <div ref={inner}>
        <div key={page} className="ob-brain-page" data-direction={direction}>
          {children}
        </div>
      </div>
    </div>
  );
}

export function Brain({ arrived, onNext, onBack }: StepProps) {
  const t = useOnboardingText();
  const named = (item: (typeof providers)[number]) =>
    item.provider === 'compatible' ? t('brain.own_server') : item.name;
  const { revealed, typing, done, skip } = useReveal(sequence, { enabled: arrived === 'forward' });
  const c = useConnect();
  const [picked, setPicked] = useState<ModelProvider>();
  const [expanded, setExpanded] = useState(false);
  const [search, setSearch] = useState('');
  const [restore, setRestore] = useState<ModelProvider>();
  const rows = useRef(new Map<ModelProvider, HTMLButtonElement>());
  const searchInput = useRef<HTMLInputElement>(null);
  const entry = providers.find((item) => item.provider === picked);
  const view: View = c.shown ? 'done' : entry ? 'setup' : 'list';
  const page = view === 'setup' ? `setup:${entry!.provider}` : view;
  const [motion, setMotion] = useState({ page, view, direction: 'forward' as 'forward' | 'back' });
  if (motion.page !== page) {
    setMotion({
      page,
      view,
      direction: depth[view] >= depth[motion.view] ? 'forward' : 'back',
    });
    if (view === 'done' && picked) setPicked(undefined);
  }

  useEffect(() => {
    if (expanded) searchInput.current?.focus();
  }, [expanded]);

  useEffect(() => {
    if (view !== 'list' || !restore) return;
    rows.current.get(restore)?.focus();
    setRestore(undefined);
  }, [view, restore]);

  async function back() {
    c.clearError();
    if (c.flow.signIn && !(await c.flow.cancel())) return;
    setRestore(picked);
    setPicked(undefined);
  }

  const keepCurrent = view === 'list' ? c.keepCurrent : undefined;
  const visible = (expanded ? providers : common).filter((item) =>
    `${named(item)} ${item.name} ${item.provider === 'compatible' ? 'Ollama LM Studio vLLM local server' : item.provider}`
      .toLowerCase()
      .includes(search.trim().toLowerCase()),
  );

  const list = (
    <>
      {expanded && (
        <SearchField
          inputRef={searchInput}
          placeholder={t('brain.search')}
          aria-label={t('brain.search')}
          value={search}
          onChange={(event) => setSearch(event.target.value)}
          onClear={() => setSearch('')}
        />
      )}
      <ul className="ob-brain-providers" aria-label={t('brain.providers')}>
        {visible.map((item) => {
          const existing = c.existing(item.provider);
          return (
            <li key={item.provider}>
              <button
                ref={(node) => {
                  if (node) rows.current.set(item.provider, node);
                  else rows.current.delete(item.provider);
                }}
                type="button"
                className="ob-brain-provider"
                disabled={c.locked}
                onClick={() => {
                  c.clearError();
                  if (existing) c.open(existing.id);
                  else setPicked(item.provider);
                }}
              >
                <Logo provider={item.provider} />
                <span className="ob-brain-provider-name">
                  {named(item)}
                  {!existing && offersModelSignIn(item.provider) && (
                    <span className="ob-brain-provider-hint">
                      {t(item.provider === 'openai' ? 'brain.chatgpt_hint' : 'brain.claude_hint')}
                    </span>
                  )}
                </span>
                {existing && (
                  <span
                    className="ob-brain-check"
                    role="img"
                    aria-label={t(
                      modelProviderInfo[item.provider].catalog === 'bundled'
                        ? 'brain.key_saved'
                        : 'brain.connected',
                    )}
                  >
                    <Check size={12} aria-hidden="true" />
                  </span>
                )}
                <ChevronRight size={12} aria-hidden="true" />
              </button>
            </li>
          );
        })}
        {!visible.length && <li className="ob-brain-empty">{t('brain.no_match')}</li>}
        {!expanded && (
          <li>
            <button
              type="button"
              className="ob-brain-provider ob-brain-more"
              disabled={c.locked}
              onClick={() => setExpanded(true)}
            >
              <span className="ob-brain-lead" aria-hidden="true">
                <ChevronDown size={12} />
              </span>
              <span className="ob-brain-provider-name">{t('brain.more')}</span>
              <span className="ob-brain-more-logos" aria-hidden="true">
                <Logo provider="deepseek" size={16} />
                <Logo provider="mistral" size={16} />
                <Logo provider="groq" size={16} />
                <Logo provider="huggingface" size={16} />
                <Logo provider="cloudflare-workers-ai" size={16} />
                <Logo provider="qwen-token-plan" size={16} />
                <Logo provider="xai" size={16} />
                <Logo provider="kimi-coding" size={16} />
              </span>
            </button>
          </li>
        )}
      </ul>
    </>
  );

  return (
    <section className="ob-step ob-brain" onClick={done ? undefined : skip}>
      <Messages
        revealed={revealed}
        typing={typing}
        className="ob-brain-messages"
        items={[<Bubble>{t('brain.intro')}</Bubble>]}
      />
      <Rise show={revealed >= 2} className="ob-brain-content">
        {!c.data && c.models.error ? (
          <Notice>
            <span data-analytics-private>{c.models.error}</span>{' '}
            <Button
              variant="ghost"
              size="sm"
              disabled={c.models.refreshing}
              onClick={() => {
                c.models.setError('');
                void c.models.refresh();
              }}
            >
              {t(c.models.refreshing ? 'brain.trying' : 'try_again')}
            </Button>
          </Notice>
        ) : !c.data ? (
          <div className="ob-brain-status">
            <Spinner />
            <p className="ob-brain-wait">{t('brain.loading')}</p>
          </div>
        ) : (
          <>
            {c.expired && (
              <p className="ob-brain-expired">
                {t('brain.expired_before', { source: modelSource(c.expired) })}{' '}
                <span data-analytics-private>{c.expired.label}</span> {t('brain.expired_after')}{' '}
                {c.expired.issue?.reason ? (
                  <>
                    <span data-analytics-private>{c.expired.issue.reason}</span>{' '}
                  </>
                ) : null}
                {t(
                  c.expired.managed
                    ? 'brain.expired_managed'
                    : c.expired.method === 'api_key'
                      ? 'brain.expired_key'
                      : 'brain.expired_account',
                )}
              </p>
            )}
            {view === 'list' && expanded ? (
              <div className="ob-brain-catalog">{list}</div>
            ) : (
              <Card page={page} direction={motion.direction}>
                {view === 'done' ? (
                  <Connected
                    c={c}
                    onReconnect={() => {
                      setPicked(c.shown!.provider);
                      c.addAnother();
                    }}
                  />
                ) : view === 'setup' ? (
                  <>
                    <header className="ob-brain-header">
                      <button
                        type="button"
                        className="ob-brain-back"
                        aria-label={t('brain.all_providers')}
                        disabled={c.locked}
                        onClick={back}
                      >
                        <ChevronLeft size={16} aria-hidden="true" />
                      </button>
                      <h3>
                        <Logo provider={entry!.provider} />
                        {named(entry!)}
                      </h3>
                    </header>
                    <div className="ob-brain-body">
                      <Setup c={c} provider={entry!.provider} />
                    </div>
                  </>
                ) : (
                  list
                )}
              </Card>
            )}
          </>
        )}
      </Rise>
      <Footer
        show={revealed >= 3}
        onBack={view === 'setup' ? back : (keepCurrent ?? onBack)}
        backLabel={t(keepCurrent ? 'brain.keep_current' : 'back')}
        busy={c.locked}
        onNext={onNext}
        nextLabel={view === 'done' && c.issue ? t('brain.continue_anyway') : undefined}
        nextDisabled={!c.ready || c.models.busy || c.checking || c.signingIn || c.verifying}
      />
    </section>
  );
}
