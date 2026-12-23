import { useEffect, useId, useRef, useState } from 'react';
import { Copy, Eye, EyeOff } from './icons';
import type {
  VaultEntry,
  VaultEntryDetails,
  VaultEntryPassword,
  VaultCardNumber,
  VaultListEntry,
} from '../../shared/contracts';
import { api, ApiError } from '../lib/api';
import { originLabel, suggestLoginName } from '../lib/vault-name';
import {
  clearVaultSecret,
  formatCardExpiry,
  parseCardExpiry,
  VaultFields,
  type VaultSecretName,
} from './vault-item-form';
import { useSettingsDraft } from './settings-drafts';
import { VaultBackButton, VaultEntryIcon, VaultSurface, VaultTitle } from './vault-surface';
import {
  AlertDialog,
  Button,
  DialogContent,
  DialogDescription,
  DialogTitle,
  Loading,
  Notice,
} from './ui';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

function hasChanges(form: HTMLFormElement, details: VaultEntryDetails) {
  const data = new FormData(form);
  if (String(data.get('label') ?? '') !== details.label) return true;
  if (
    String(data.get('cardNumber') ?? '').trim() ||
    Boolean(data.get('password')) ||
    String(data.get('authenticatorKey') ?? '').trim() ||
    data.get('removeAuthenticator')
  )
    return true;
  if (details.kind === 'login') return String(data.get('username') ?? '') !== details.username;
  const expiry = parseCardExpiry(data.get('expiry'));
  return (
    String(data.get('cardholder') ?? '') !== details.cardholder ||
    expiry?.expiryMonth !== details.expiryMonth ||
    expiry?.expiryYear !== details.expiryYear
  );
}

export function VaultDetails({
  entry,
  autoFocus,
  backLabel,
  onClose,
  onSaved,
  onDeleted,
  visible = true,
  children,
}: {
  entry: VaultEntry;
  visible?: boolean;
  autoFocus?: boolean;
  backLabel: string;
  onClose(): boolean | void;
  onSaved(entry: VaultListEntry): void;
  onDeleted(id: string): void;
  children?: React.ReactNode | ((details: VaultEntryDetails) => React.ReactNode);
}) {
  useInterfaceLanguage();
  const [details, setDetails] = useState<VaultEntryDetails | null>(null);
  const [detailsError, setDetailsError] = useState(false);
  const [secrets, setSecrets] = useState<Partial<Record<VaultSecretName, string>>>({});
  const [busy, setBusy] = useState<{
    action: 'identity' | 'show' | 'copy';
    name?: VaultSecretName;
  } | null>(null);
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  const [deleting, setDeleting] = useState(false);
  const [editing, setEditing] = useState(false);
  const deleteTrigger = useRef<HTMLButtonElement>(null);
  const [saving, setSaving] = useState(false);
  const [dirty, setDirty] = useState(false);
  const [formRevision, setFormRevision] = useState(0);
  const formId = useId();
  const bar = useRef<HTMLDivElement>(null);
  const editForm = useRef<HTMLFormElement>(null);
  const footer = useRef<HTMLDivElement>(null);
  const previousDeleting = useRef(deleting);
  const active = useRef(false);
  const detailsRequest = useRef<AbortController | null>(null);
  const actionRequest = useRef<AbortController | null>(null);
  const saveRequest = useRef<AbortController | null>(null);
  const actionGeneration = useRef(0);
  const isCard = entry.kind === 'card';
  const unreadable = 'unreadable' in entry && entry.unreadable === true;
  const item = uiText(isCard ? 'vault.the_card' : 'vault.the_login');
  const identityName =
    details?.kind === 'login'
      ? (details.identifierLabel ?? uiText('vault.username_or_email'))
      : isCard
        ? uiText('common.cardholder_name')
        : uiText('vault.username_or_email');

  function cancelAction() {
    actionGeneration.current += 1;
    actionRequest.current?.abort();
    actionRequest.current = null;
  }

  function hideRevealed() {
    cancelAction();
    setSecrets({});
    setBusy(null);
    setError('');
    setNotice('');
  }

  function hideSecrets() {
    hideRevealed();
    clearVaultSecret(editForm.current);
    updateDirty();
  }

  function updateDirty() {
    if (details && editForm.current && !saving) setDirty(hasChanges(editForm.current, details));
  }

  const hideSecretsRef = useRef(hideSecrets);
  hideSecretsRef.current = hideSecrets;

  useEffect(() => {
    if (!visible) hideRevealed();
  }, [visible]);

  async function loadDetails() {
    detailsRequest.current?.abort();
    const request = new AbortController();
    detailsRequest.current = request;
    setDetailsError(false);
    try {
      const value = await api<VaultEntryDetails>(
        `/api/vault/${encodeURIComponent(entry.id)}/details`,
        { method: 'POST', body: '{}', cache: 'no-store', signal: request.signal },
      );
      if (!active.current || request.signal.aborted || detailsRequest.current !== request) return;
      if (value.id !== entry.id || value.kind !== entry.kind)
        throw new Error(uiText('common.unexpected_item'));
      setDetails(value);
    } catch {
      if (active.current && !request.signal.aborted && detailsRequest.current === request)
        setDetailsError(true);
    }
  }

  useEffect(() => {
    active.current = true;
    if (unreadable) setDetailsError(true);
    else void loadDetails();
    const clear = () => hideSecretsRef.current();
    const hidden = () => {
      if (document.hidden) clear();
    };
    window.addEventListener('blur', clear);
    document.addEventListener('visibilitychange', hidden);
    return () => {
      active.current = false;
      detailsRequest.current?.abort();
      saveRequest.current?.abort();
      cancelAction();
      clearVaultSecret(editForm.current);
      window.removeEventListener('blur', clear);
      document.removeEventListener('visibilitychange', hidden);
    };
  }, [entry.id]);

  useEffect(() => {
    if (previousDeleting.current === deleting) return;
    previousDeleting.current = deleting;
    if (deleting) footer.current?.querySelector<HTMLButtonElement>('button')?.focus();
    else deleteTrigger.current?.focus();
  }, [deleting]);

  useEffect(() => {
    if (editing) editForm.current?.querySelector<HTMLInputElement>('input[name="label"]')?.focus();
  }, [editing]);

  useEffect(() => {
    if (formRevision) bar.current?.querySelector<HTMLButtonElement>('[data-vault-edit]')?.focus();
  }, [formRevision]);

  function discardChanges() {
    hideSecrets();
    setFormRevision((value) => value + 1);
    setDirty(false);
    setEditing(false);
  }

  useSettingsDraft(`vault-edit-${entry.id}`, {
    changes:
      editing && dirty && details
        ? [
            {
              label: uiText('section.vault'),
              before: details.label,
              after: uiText('common.unsaved_edits'),
            },
          ]
        : [],
    busy: saving,
    inline: true,
    save: persist,
    discard: discardChanges,
  });

  async function saveChanges(event: React.FormEvent<HTMLFormElement>) {
    event.preventDefault();
    await persist();
  }

  async function persist() {
    const form = editForm.current;
    if (!details || saving || deleting || !active.current || !form) return false;
    if (!hasChanges(form, details)) {
      discardChanges();
      return true;
    }
    if (!form.reportValidity()) return false;
    const data = new FormData(form);
    const expiry = isCard ? parseCardExpiry(data.get('expiry')) : null;
    if (isCard && !expiry) {
      setError(uiText('vault.enter_an_expiry_date_as'));
      editForm.current?.querySelector<HTMLInputElement>('input[name="expiry"]')?.focus();
      return false;
    }
    const username = String(data.get('username') ?? '');
    const cardholder = String(data.get('cardholder') ?? '');
    let replacement = String(data.get(isCard ? 'cardNumber' : 'password') ?? '');
    if (isCard && !replacement.trim()) replacement = '';
    const hasPassword =
      details.kind === 'login' && (Boolean(replacement) || details.hasPassword !== false);
    let authenticatorKey = data.get('removeAuthenticator')
      ? ''
      : String(data.get('authenticatorKey') ?? '').trim() || undefined;
    const hasAuthenticator =
      details.kind === 'login' &&
      (authenticatorKey === undefined ? details.hasAuthenticator : Boolean(authenticatorKey));
    let body = JSON.stringify(
      isCard
        ? {
            kind: 'card',
            label: String(data.get('label') ?? ''),
            cardholder,
            ...expiry,
            ...(replacement ? { cardNumber: replacement } : {}),
          }
        : {
            label:
              String(data.get('label') ?? '').trim() ||
              suggestLoginName(entry.kind === 'login' ? entry.origin : ''),
            username,
            ...(replacement ? { password: replacement } : {}),
            ...(authenticatorKey === undefined ? {} : { authenticatorKey }),
          },
    );
    replacement = '';
    authenticatorKey = undefined;
    data.delete('password');
    data.delete('cardNumber');
    data.delete('authenticatorKey');
    hideSecrets();
    const request = new AbortController();
    saveRequest.current = request;
    const current = () =>
      active.current && !request.signal.aborted && saveRequest.current === request;
    setSaving(true);
    try {
      const pending = api<VaultEntry>(`/api/vault/${encodeURIComponent(entry.id)}`, {
        method: 'PATCH',
        body,
        cache: 'no-store',
        signal: request.signal,
      });
      body = '';
      const updated = await pending;
      if (!current()) return false;
      if (
        updated.id !== entry.id ||
        updated.kind !== details.kind ||
        (updated.kind === 'login' && details.kind === 'login' && updated.origin !== details.origin)
      )
        throw new Error(uiText('common.unexpected_item'));
      setDetails(
        updated.kind === 'card'
          ? { ...updated, cardholder }
          : { ...updated, username, hasPassword, hasAuthenticator },
      );
      setFormRevision((value) => value + 1);
      setDirty(false);
      setEditing(false);
      setNotice(isCard ? uiText('common.card_updated') : uiText('common.login_updated'));
      onSaved(updated.kind === 'card' ? updated : { ...updated, username });
      return true;
    } catch (error) {
      if (current())
        setError(
          error instanceof ApiError
            ? error.message
            : isCard
              ? uiText('vault.this_card_could_not_be')
              : uiText('vault.this_login_could_not_be'),
        );
      return false;
    } finally {
      body = '';
      if (current()) {
        saveRequest.current = null;
        setSaving(false);
      }
    }
  }

  async function remove() {
    if (saving || !active.current || !deleting) return;
    const request = new AbortController();
    saveRequest.current = request;
    const current = () =>
      active.current && !request.signal.aborted && saveRequest.current === request;
    setSaving(true);
    setError('');
    try {
      await api(`/api/vault/${encodeURIComponent(entry.id)}`, {
        method: 'DELETE',
        cache: 'no-store',
        signal: request.signal,
      });
      if (!current()) return;
      active.current = false;
      detailsRequest.current?.abort();
      hideSecrets();
      setDetails(null);
      onDeleted(entry.id);
    } catch {
      if (current()) setError(uiText('vault.this_could_not_be_deleted', { item }));
    } finally {
      if (current()) {
        saveRequest.current = null;
        setSaving(false);
      }
    }
  }

  async function performAction(action: 'identity' | 'show' | 'copy', name?: VaultSecretName) {
    if (!details || busy || saving || deleting || !active.current || document.hidden) return;
    cancelAction();
    const generation = actionGeneration.current;
    const request = new AbortController();
    actionRequest.current = request;
    const current = () =>
      active.current &&
      generation === actionGeneration.current &&
      !request.signal.aborted &&
      !document.hidden;
    const secretLabel = uiText(name === 'cardNumber' ? 'vault.card_number' : 'vault.password');
    setBusy({ action, name });
    setError('');
    setNotice('');
    let value = '';
    try {
      if (action === 'identity')
        value = details.kind === 'card' ? details.cardholder : details.username;
      else if (name && secrets[name] !== undefined) value = secrets[name]!;
      else if (name) {
        const result = await api<VaultEntryPassword | VaultCardNumber>(
          `/api/vault/${encodeURIComponent(entry.id)}/${name === 'cardNumber' ? 'card-number' : 'password'}`,
          { method: 'POST', body: '{}', cache: 'no-store', signal: request.signal },
        );
        if (!current()) return;
        value = 'password' in result ? result.password : result.cardNumber;
      }
      if (!current()) return;
      if (action === 'show' && name) {
        const revealed = value;
        setSecrets((previous) => ({ ...previous, [name]: revealed }));
      } else {
        const copying = navigator.clipboard.writeText(value);
        value = '';
        await copying;
        if (current())
          setNotice(
            action === 'identity'
              ? uiText('common.copied_2', { identityName })
              : uiText('common.copied_3', {
                  secretLabel: secretLabel[0].toUpperCase() + secretLabel.slice(1),
                }),
          );
      }
    } catch {
      if (current()) {
        setSecrets({});
        setError(
          action === 'show'
            ? uiText('vault.the_could_not_be_shown', { secretLabel })
            : uiText('vault.could_not_copy_to_the'),
        );
      }
    } finally {
      value = '';
      if (current()) {
        actionRequest.current = null;
        setBusy(null);
      }
    }
  }

  function secretControls(name: VaultSecretName, label: string, mask: string) {
    const value = secrets[name];
    return (
      <>
        {value === undefined ? (
          <span className="vault-password-mask" aria-label={uiText('common.hidden', { label })}>
            {mask}
          </span>
        ) : (
          <span className="vault-detail-value vault-password-visible">{value}</span>
        )}
        <div className="vault-detail-actions">
          <Button
            type="button"
            variant="ghost"
            size="icon"
            aria-label={`${value === undefined ? uiText('common.show') : uiText('common.hide')} ${label.toLowerCase()}`}
            aria-pressed={value !== undefined}
            disabled={saving || (value === undefined && busy !== null)}
            onClick={() =>
              value === undefined ? void performAction('show', name) : hideRevealed()
            }
          >
            {value === undefined ? <Eye size={16} /> : <EyeOff size={16} />}
          </Button>
          <Button
            type="button"
            variant="ghost"
            size="icon"
            aria-label={uiText('common.copy_3', { label: label.toLowerCase() })}
            disabled={saving || busy !== null}
            onClick={() => void performAction('copy', name)}
          >
            <Copy size={16} aria-hidden="true" />
          </Button>
        </div>
      </>
    );
  }

  function close() {
    if (saving) return;
    if (editing) {
      discardChanges();
      return;
    }
    hideSecrets();
    return onClose();
  }

  function startEditing() {
    hideRevealed();
    setEditing(true);
  }

  const host = entry.kind === 'login' ? originLabel(entry.origin) : '';
  const name = details?.label ?? entry.label;
  const removal = uiText('vault.nod_will_remove_from_your', {
    name,
    host: host ? ` for ${host}` : '',
  });
  const copyButton = (label: string, onClick: () => void) => (
    <Button
      type="button"
      variant="ghost"
      size="icon"
      aria-label={uiText('common.copy_3', { label: label.toLowerCase() })}
      disabled={saving || busy !== null}
      onClick={onClick}
    >
      <Copy size={16} aria-hidden="true" />
    </Button>
  );
  const field = (label: string, value: React.ReactNode, actions?: React.ReactNode) => (
    <div className="vault-inset-row">
      <span className="vault-inset-label">{label}</span>
      <div className="vault-inset-value">
        {value}
        {actions && <div className="vault-detail-actions">{actions}</div>}
      </div>
    </div>
  );

  return (
    <VaultSurface label={name} autoFocus={autoFocus} onClose={close}>
      <div className="vault-bar" ref={bar}>
        <VaultBackButton label={backLabel} onClick={close} />
        <div className="vault-bar-actions">
          {editing ? (
            <>
              <Button
                type="button"
                variant="ghost"
                size="sm"
                disabled={saving}
                onClick={discardChanges}
              >
                {uiText('common.cancel')}
              </Button>
              <Button type="submit" size="sm" form={formId} disabled={saving || !dirty}>
                {saving ? uiText('common.saving') : uiText('common.save_2')}
              </Button>
            </>
          ) : (
            <>
              {(details || detailsError) && (
                <Button
                  ref={deleteTrigger}
                  type="button"
                  variant="outline"
                  size="sm"
                  className="vault-delete"
                  disabled={saving}
                  onClick={() => {
                    hideSecrets();
                    setDeleting(true);
                  }}
                >
                  {uiText('common.delete')}
                </Button>
              )}
              <Button
                type="button"
                variant="outline"
                size="sm"
                data-vault-edit
                disabled={!details || saving}
                onClick={startEditing}
              >
                {uiText('common.edit_5')}
              </Button>
            </>
          )}
        </div>
      </div>
      <div className="vault-hero">
        <span className="vault-hero-icon" aria-hidden="true">
          <VaultEntryIcon entry={entry} size={56} />
        </span>
        <VaultTitle>{name}</VaultTitle>
        <p>
          {entry.kind === 'card' ? (
            `${entry.brand} •••• ${entry.last4}`
          ) : (
            <a href={entry.origin} target="_blank" rel="noopener noreferrer">
              {host}
            </a>
          )}
        </p>
      </div>
      {!details ? (
        detailsError ? (
          <div className="vault-inset-note">
            <Notice>
              {unreadable
                ? uiText('vault.the_current_vault_key_cant')
                : uiText('vault.this_could_not_be_opened', { item })}
            </Notice>
            {!unreadable && (
              <Button variant="outline" onClick={() => void loadDetails()}>
                {uiText('common.try_again')}
              </Button>
            )}
          </div>
        ) : (
          <Loading label={uiText('common.opening_2', { item })} />
        )
      ) : editing ? (
        <form
          id={formId}
          key={formRevision}
          ref={editForm}
          onSubmit={(event) => void saveChanges(event)}
          onInput={updateDirty}
          className="vault-inset vault-edit-form"
          autoComplete="off"
        >
          <VaultFields kind={entry.kind} details={details} disabled={saving} />
        </form>
      ) : (
        <div className="vault-inset">
          {field(
            identityName,
            <span className="vault-detail-value">
              {details.kind === 'card' ? details.cardholder : details.username || '—'}
            </span>,
            copyButton(identityName, () => void performAction('identity')),
          )}
          {details.kind === 'card' ? (
            <>
              {field(
                uiText('common.card_number_2'),
                secretControls(
                  'cardNumber',
                  uiText('common.card_number_2'),
                  `•••• ${details.last4}`,
                ),
              )}
              {field(
                uiText('common.expiry_date'),
                <span className="vault-detail-value">
                  {formatCardExpiry(details.expiryMonth, details.expiryYear)}
                </span>,
              )}
            </>
          ) : (
            <>
              {field(
                uiText('common.password'),
                details.hasPassword === false ? (
                  <span className="vault-secret-empty">{uiText('common.not_saved')}</span>
                ) : (
                  secretControls('password', uiText('common.password'), '••••••••')
                ),
              )}
              {field(
                uiText('common.authenticator'),
                details.hasAuthenticator ? (
                  <span className="vault-detail-value">{uiText('common.saved_2')}</span>
                ) : (
                  <span className="vault-secret-empty">{uiText('common.not_saved')}</span>
                ),
              )}
            </>
          )}
        </div>
      )}
      {error && !deleting && <Notice>{error}</Notice>}
      <p className={notice ? 'vault-detail-status' : 'sr-only'} role="status" aria-live="polite">
        {notice}
      </p>
      {details && !editing && (typeof children === 'function' ? children(details) : children)}
      <AlertDialog
        open={deleting}
        onOpenChange={(open) => {
          if (!open && !saving) {
            setError('');
            setDeleting(false);
          }
        }}
      >
        <DialogContent
          className="vault-confirm"
          initialFocus={() => footer.current?.querySelector<HTMLButtonElement>('button') ?? true}
          finalFocus={false}
        >
          <DialogTitle>{uiText('vault.delete_this', { item })}</DialogTitle>
          <DialogDescription>{removal}</DialogDescription>
          {error && <Notice>{error}</Notice>}
          <div ref={footer} className="vault-confirm-actions">
            <Button
              variant="outline"
              disabled={saving}
              onClick={() => {
                setError('');
                setDeleting(false);
              }}
            >
              {uiText('common.cancel')}
            </Button>
            <Button variant="destructive" disabled={saving} onClick={() => void remove()}>
              {saving ? uiText('common.deleting') : uiText('common.delete_2', { item })}
            </Button>
          </div>
        </DialogContent>
      </AlertDialog>
    </VaultSurface>
  );
}
