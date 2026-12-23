import { useLayoutEffect, useState } from 'react';
import type { SpeechVoice } from '../../shared/speech';
import { useModels } from '../hooks/use-models';
import { Check, ExternalLink, RefreshCw } from './icons';
import { modelProviderNames } from '../../shared/models';
import { ModelKeyHelp } from './models';
import { useSettingsDraft } from './settings-drafts';
import { navigate } from '../lib/navigation';
import type { ModelConnection } from '../../shared/models';
import { AlertDialog, Button, DialogContent, DialogTitle, Field, Input, Notice } from './ui';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

export function VoiceConnections({
  voices,
  provider,
  onRefresh,
  onConnected,
  onBusyChange,
  onDirtyChange,
  disabled = false,
}: {
  voices: readonly SpeechVoice[];
  provider: 'elevenlabs' | 'openrouter' | 'openai';
  onRefresh(): Promise<void>;
  onConnected(): void;
  onBusyChange(busy: boolean): void;
  onDirtyChange(dirty: boolean): void;
  disabled?: boolean;
}) {
  useInterfaceLanguage();
  const models = useModels();
  const [keyProvider, setKeyProvider] = useState<'elevenlabs' | 'openrouter' | 'openai' | null>(
    null,
  );
  const [key, setKey] = useState('');
  const [refreshing, setRefreshing] = useState(false);
  const [disconnecting, setDisconnecting] = useState<ModelConnection | null>(null);
  const busy = models.busy || refreshing;
  const dirty = Boolean(key.trim());
  useLayoutEffect(() => {
    onBusyChange(busy);
    return () => onBusyChange(false);
  }, [busy, onBusyChange]);
  useLayoutEffect(() => {
    onDirtyChange(dirty);
    return () => onDirtyChange(false);
  }, [dirty, onDirtyChange]);
  async function saveKey() {
    if (disabled || busy || !key.trim()) return false;
    const saved = await models.change('/api/models/keys', 'POST', { provider, key: key.trim() });
    if (saved) {
      setKey('');
      setKeyProvider(null);
      onConnected();
    }
    return saved;
  }
  useSettingsDraft('voice-connection', {
    changes: dirty
      ? [
          {
            label: uiText('voice.voice_connection', { provider: modelProviderNames[provider] }),
            before: uiText('common.not_saved'),
            after: uiText('models.connection_details_entered'),
          },
        ]
      : [],
    busy,
    save: saveKey,
    discard: () => {
      setKey('');
      setKeyProvider(null);
      models.setError('');
    },
  });
  function addKey(provider: 'elevenlabs' | 'openrouter' | 'openai') {
    setKey('');
    models.setError('');
    setKeyProvider(provider);
  }
  const directConnections =
    models.data?.connections.filter(
      (connection) => connection.provider === provider && connection.method !== 'subscription',
    ) ?? [];
  const eligibleConnections = directConnections.filter(
    (connection) => connection.status === 'connected',
  );
  const selectedConnection = eligibleConnections.find(
    (connection) => connection.id === models.data?.selection?.connectionId,
  );
  const ambiguous = eligibleConnections.length > 1 && !selectedConnection;
  const available = voices.some(
    (voice) =>
      voice.source === provider ||
      (!voice.source &&
        (provider === 'openrouter'
          ? /^(elevenlabs|kokoro):/.test(voice.id)
          : voice.id.startsWith(provider === 'elevenlabs' ? 'elevenlabs-direct:' : 'openai:'))),
  );
  const connected =
    available ||
    models.data?.connections.some(
      (connection) =>
        connection.provider === provider &&
        connection.status === 'connected' &&
        connection.method !== 'subscription',
    );
  return (
    <div className="voice-connections">
      {!models.data && models.loading && !available ? (
        <p className="field-hint" role="status">
          {uiText('common.loading_connection')}
        </p>
      ) : (
        (models.data || available) && (
          <section className="voice-connect-option" key={provider}>
            {!connected && (
              <p className="field-hint">
                {provider === 'elevenlabs'
                  ? uiText('voice.connect_your_elevenlabs_account_to')
                  : provider === 'openrouter'
                    ? uiText('voice.elevenlabs_and_more_using_your')
                    : uiText('voice.connect_with_an_openai_api')}
              </p>
            )}
            {connected && keyProvider !== provider && (
              <>
                <p className="voice-connection-status">
                  {available && <Check size={14} aria-hidden="true" />}
                  {available
                    ? uiText('voice.uses_your_connection', {
                        provider: modelProviderNames[provider],
                      })
                    : uiText('voice.no_voices_are_available_from', {
                        provider: modelProviderNames[provider],
                      })}
                </p>
                {provider === 'elevenlabs' && (
                  <div className="voice-connect-actions">
                    <a
                      className="voice-library-link"
                      href="https://elevenlabs.io/app/voice-library"
                      target="_blank"
                      rel="noreferrer"
                    >
                      {uiText('common.browse_voices')} <ExternalLink size={13} />
                    </a>
                    <Button
                      type="button"
                      variant="ghost"
                      size="sm"
                      disabled={disabled || (busy && !refreshing) || Boolean(key.trim())}
                      aria-disabled={refreshing || undefined}
                      onClick={() => {
                        if (refreshing) return;
                        setRefreshing(true);
                        void onRefresh().finally(() => setRefreshing(false));
                      }}
                    >
                      <RefreshCw
                        size={14}
                        className={refreshing ? 'voice-preview-loading' : undefined}
                      />
                      {uiText('common.refresh_voices')}
                    </Button>
                  </div>
                )}
              </>
            )}
            {keyProvider !== provider && (
              <div className="voice-connect-actions">
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  disabled={disabled || busy || Boolean(key.trim())}
                  onClick={() => addKey(provider)}
                >
                  {connected ? uiText('voice.add_api_key') : uiText('common.connect_2')}
                </Button>
              </div>
            )}
            {directConnections.length > 0 && (
              <div className="voice-connect-manage">
                {directConnections.map((connection) => (
                  <div className="voice-connection-entry" key={connection.id}>
                    <span className="voice-connection-identity" data-analytics-private>
                      <span>
                        {connection.managed
                          ? uiText('voice.set_up_on_this_device')
                          : connection.method === 'oauth'
                            ? connection.label
                            : connection.keyEnding
                              ? uiText('common.key', { keyEnding: connection.keyEnding })
                              : uiText('common.saved_key')}
                      </span>
                      <small>
                        {connection.status === 'reconnect'
                          ? uiText('voice.reconnect_to_continue')
                          : connection.status === 'loading'
                            ? uiText('common.loading_connection')
                            : connection.id === selectedConnection?.id
                              ? uiText('voice.selected_model_connection')
                              : uiText('common.connected_2')}
                      </small>
                    </span>
                    {!connection.managed && (
                      <div className="voice-connect-actions">
                        <Button
                          type="button"
                          variant="ghost"
                          size="sm"
                          disabled={disabled || busy || Boolean(key.trim())}
                          onClick={() => setDisconnecting(connection)}
                        >
                          {uiText('common.disconnect')}
                        </Button>
                      </div>
                    )}
                  </div>
                ))}
                {ambiguous && (
                  <p className="field-hint">
                    {provider === 'elevenlabs' ? (
                      uiText('voice.keep_one_elevenlabs_connection_to')
                    ) : (
                      <>
                        {uiText('common.choose_a')} {modelProviderNames[provider]}{' '}
                        {uiText('voice.model_connection_in')}{' '}
                        <a
                          href="/settings/models"
                          onClick={(event) => {
                            if (
                              event.button ||
                              event.metaKey ||
                              event.ctrlKey ||
                              event.shiftKey ||
                              event.altKey
                            )
                              return;
                            event.preventDefault();
                            navigate('/settings/models');
                          }}
                        >
                          {uiText('common.models')}
                        </a>
                        {uiText('voice.or_disconnect_extra_accounts')}
                      </>
                    )}
                  </p>
                )}
              </div>
            )}
            {keyProvider === provider && (
              <form
                className="voice-connect-form"
                onSubmit={(event) => {
                  event.preventDefault();
                  void saveKey();
                }}
              >
                <Field label={uiText('voice.api_key', { provider: modelProviderNames[provider] })}>
                  <Input
                    type="password"
                    data-analytics-private
                    value={key}
                    required
                    minLength={8}
                    maxLength={32000}
                    autoComplete="off"
                    spellCheck={false}
                    autoFocus
                    disabled={disabled || busy}
                    onChange={(event) => setKey(event.target.value)}
                  />
                </Field>
                <ModelKeyHelp provider={provider} />
                {provider === 'elevenlabs' && (
                  <p className="field-hint">{uiText('voice.allow_text_to_speech_speech')}</p>
                )}
                <div className="voice-connect-actions">
                  <Button type="submit" size="sm" disabled={disabled || busy || !key.trim()}>
                    {models.busy ? uiText('common.connecting') : uiText('common.connect_2')}
                  </Button>
                  <Button
                    type="button"
                    variant="ghost"
                    size="sm"
                    disabled={disabled || busy}
                    onClick={() => {
                      setKey('');
                      setKeyProvider(null);
                      models.setError('');
                    }}
                  >
                    {uiText('common.cancel')}
                  </Button>
                </div>
              </form>
            )}
          </section>
        )
      )}
      {models.error && (
        <Notice>
          {models.error}
          {!models.data && (
            <Button
              type="button"
              variant="ghost"
              size="sm"
              disabled={models.refreshing}
              onClick={() => {
                models.setError('');
                void models.refresh();
              }}
            >
              {uiText('common.try_again')}
            </Button>
          )}
        </Notice>
      )}
      <AlertDialog
        open={disconnecting !== null}
        onOpenChange={(open) => {
          if (!open && !models.busy) setDisconnecting(null);
        }}
      >
        <DialogContent>
          <DialogTitle>
            {uiText('common.disconnect_2', { provider: modelProviderNames[provider] })}
          </DialogTitle>
          <p className="field-hint">{uiText('voice.voices_and_models_using_this')}</p>
          {models.error && <Notice>{models.error}</Notice>}
          <div className="dialog-actions">
            <Button
              type="button"
              variant="ghost"
              disabled={models.busy}
              onClick={() => setDisconnecting(null)}
            >
              {uiText('common.cancel')}
            </Button>
            <Button
              type="button"
              variant="destructive"
              disabled={models.busy}
              onClick={() => {
                if (!disconnecting) return;
                void models
                  .change(`/api/models/connections/${disconnecting.id}`, 'DELETE')
                  .then((removed) => {
                    if (removed) {
                      setDisconnecting(null);
                      void onRefresh();
                    }
                  });
              }}
            >
              {uiText('common.disconnect')}
            </Button>
          </div>
        </DialogContent>
      </AlertDialog>
    </div>
  );
}
