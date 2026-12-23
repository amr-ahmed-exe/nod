import { useEffect, useId, useRef, useState } from 'react';
import { CreditCard, Globe } from './icons';
import type { VaultEntry, VaultEntryDetails, VaultListEntry } from '../../shared/contracts';
import { api, ApiError } from '../lib/api';
import { Checkbox } from './check-controls';
import { Button, Field, Input, Notice } from './ui';
import { suggestLoginName } from '../lib/vault-name';
import { VaultTitle } from './vault-surface';
import { useSettingsDraft } from './settings-drafts';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

function filled(form: HTMLFormElement | null) {
  return Boolean(form && [...new FormData(form).values()].some((value) => String(value).trim()));
}

export function formatCardExpiry(month: number, year: number) {
  return `${String(month).padStart(2, '0')} / ${year}`;
}

export function parseCardExpiry(value: FormDataEntryValue | null) {
  const match = String(value ?? '').match(/^\s*(0?[1-9]|1[0-2])\s*\/\s*(\d{2}|\d{4})\s*$/);
  if (!match) return null;
  return {
    expiryMonth: Number(match[1]),
    expiryYear: match[2].length === 2 ? 2000 + Number(match[2]) : Number(match[2]),
  };
}

export function clearVaultSecret(form: HTMLFormElement | null) {
  form
    ?.querySelectorAll<HTMLInputElement>(
      'input[name="password"], input[name="cardNumber"], input[name="authenticatorKey"]',
    )
    .forEach((input) => (input.value = ''));
}

export type VaultSecretName = 'password' | 'cardNumber';

function VaultSecretField({
  name,
  label,
  editing,
  saved = true,
  disabled,
}: {
  name: VaultSecretName;
  label: string;
  editing: boolean;
  saved?: boolean;
  disabled: boolean;
}) {
  useInterfaceLanguage();
  return (
    <Field label={name === 'password' ? `${label} (optional)` : label}>
      <Input
        name={name}
        type="password"
        placeholder={
          editing
            ? saved
              ? uiText('vault.leave_blank_to_keep_current')
              : uiText('common.not_saved')
            : undefined
        }
        inputMode={name === 'password' ? undefined : 'numeric'}
        autoComplete={name === 'cardNumber' ? 'cc-number' : 'new-password'}
        maxLength={name === 'cardNumber' ? 32 : 8192}
        required={!editing && name === 'cardNumber'}
        disabled={disabled}
      />
    </Field>
  );
}

function AuthenticatorKeyField({ saved, disabled }: { saved: boolean; disabled: boolean }) {
  useInterfaceLanguage();
  const [removing, setRemoving] = useState(false);
  return (
    <>
      <Field label={uiText('vault.authenticator_key_optional')}>
        <Input
          name="authenticatorKey"
          type="password"
          placeholder={
            removing
              ? uiText('vault.will_be_removed')
              : saved
                ? uiText('vault.leave_blank_to_keep_current')
                : uiText('vault.setup_key_or_otpauth_link')
          }
          autoComplete="off"
          autoCapitalize="none"
          spellCheck={false}
          maxLength={2048}
          disabled={disabled || removing}
        />
      </Field>
      {saved && (
        <label className="vault-check">
          <Checkbox
            name="removeAuthenticator"
            checked={removing}
            disabled={disabled}
            onCheckedChange={setRemoving}
          />
          <span>{uiText('vault.remove_saved_key')}</span>
        </label>
      )}
    </>
  );
}

export function VaultFields({
  kind,
  details,
  disabled,
}: {
  kind: 'login' | 'card';
  details?: VaultEntryDetails;
  disabled: boolean;
}) {
  useInterfaceLanguage();
  const identityLabel =
    details?.kind === 'login'
      ? (details.identifierLabel ?? uiText('vault.username_or_email'))
      : kind === 'card'
        ? uiText('common.cardholder_name')
        : uiText('vault.username_or_email');
  return (
    <>
      <Field label={uiText('common.name')}>
        <Input
          name="label"
          defaultValue={details?.label}
          placeholder={
            kind === 'card'
              ? uiText('vault.for_example_everyday_card')
              : uiText('vault.for_example_work_account')
          }
          required={kind === 'card'}
          maxLength={100}
          disabled={disabled}
        />
      </Field>
      {kind === 'login' && (
        <Field label={uiText('common.website_domain')}>
          <Input
            name="origin"
            defaultValue={details?.kind === 'login' ? details.origin : undefined}
            readOnly={Boolean(details)}
            placeholder="example.com"
            autoCapitalize="none"
            spellCheck={false}
            required
            maxLength={2048}
            disabled={disabled}
          />
        </Field>
      )}
      <Field label={identityLabel}>
        <Input
          name={kind === 'card' ? 'cardholder' : 'username'}
          defaultValue={details?.kind === 'card' ? details.cardholder : (details?.username ?? '')}
          autoComplete={kind === 'card' ? 'cc-name' : 'username'}
          autoCapitalize="none"
          spellCheck={false}
          maxLength={kind === 'card' ? 200 : 320}
          required={kind === 'card'}
          disabled={disabled}
        />
      </Field>
      <VaultSecretField
        name={kind === 'card' ? 'cardNumber' : 'password'}
        label={kind === 'card' ? uiText('common.card_number_2') : uiText('common.password')}
        editing={Boolean(details)}
        saved={details?.kind !== 'login' || details.hasPassword !== false}
        disabled={disabled}
      />
      {kind === 'login' && (
        <AuthenticatorKeyField
          saved={details?.kind === 'login' && details.hasAuthenticator}
          disabled={disabled}
        />
      )}
      {kind === 'card' && (
        <Field label={uiText('common.expiry_date')}>
          <Input
            name="expiry"
            defaultValue={
              details?.kind === 'card'
                ? formatCardExpiry(details.expiryMonth, details.expiryYear)
                : ''
            }
            placeholder="MM / YYYY"
            inputMode="numeric"
            autoComplete="cc-exp"
            maxLength={9}
            required
            disabled={disabled}
          />
        </Field>
      )}
    </>
  );
}

export function VaultItemForm({
  kind,
  onSaved,
  onCancel,
  onSavingChange,
}: {
  kind: 'login' | 'card';
  onSaved(entry: VaultListEntry): void;
  onCancel(): void;
  onSavingChange?(saving: boolean): void;
}) {
  useInterfaceLanguage();
  const formId = useId();
  const [saving, setSaving] = useState(false);
  useEffect(() => onSavingChange?.(saving), [saving, onSavingChange]);
  const [error, setError] = useState('');
  const [dirty, setDirty] = useState(false);
  const form = useRef<HTMLFormElement>(null);
  const active = useRef(false);
  const request = useRef<AbortController | null>(null);
  useSettingsDraft(`vault-new-${kind}`, {
    changes: dirty
      ? [
          {
            label: 'Vault',
            before: '',
            after: kind === 'card' ? uiText('common.new_card') : uiText('common.new_login_2'),
          },
        ]
      : [],
    busy: saving,
    inline: true,
    save: persist,
    discard: () => {
      form.current?.reset();
      setDirty(false);
      onCancel();
    },
  });
  useEffect(() => {
    active.current = true;
    form.current?.querySelector<HTMLInputElement>('input[name="label"]')?.focus();
    const clear = () => {
      clearVaultSecret(form.current);
      setDirty(filled(form.current));
    };
    const hidden = () => document.hidden && clear();
    window.addEventListener('blur', clear);
    document.addEventListener('visibilitychange', hidden);
    return () => {
      active.current = false;
      request.current?.abort();
      clear();
      window.removeEventListener('blur', clear);
      document.removeEventListener('visibilitychange', hidden);
    };
  }, []);

  async function submit(event: React.FormEvent<HTMLFormElement>) {
    event.preventDefault();
    await persist();
  }

  async function persist() {
    if (saving || !active.current || !form.current?.reportValidity()) return false;
    const values = new FormData(form.current);
    const expiry = kind === 'card' ? parseCardExpiry(values.get('expiry')) : null;
    if (kind === 'card' && !expiry) {
      setError(uiText('vault.enter_an_expiry_date_as'));
      form.current?.querySelector<HTMLInputElement>('input[name="expiry"]')?.focus();
      return false;
    }
    const origin = String(values.get('origin') ?? '').trim();
    const label =
      String(values.get('label') ?? '').trim() ||
      (kind === 'login'
        ? suggestLoginName(origin.includes('://') ? origin : `https://${origin}`)
        : '');
    const username = String(values.get('username') ?? '').trim();
    if (kind === 'login' && !username && !values.get('password')) {
      setError(uiText('vault.add_a_username_email_or'));
      form.current?.querySelector<HTMLInputElement>('input[name="username"]')?.focus();
      return false;
    }
    let body = JSON.stringify(
      kind === 'card'
        ? {
            kind,
            label,
            cardholder: String(values.get('cardholder') ?? ''),
            cardNumber: String(values.get('cardNumber') ?? ''),
            ...expiry,
          }
        : {
            label,
            origin,
            username,
            password: String(values.get('password') ?? ''),
            ...(String(values.get('authenticatorKey') ?? '').trim()
              ? { authenticatorKey: String(values.get('authenticatorKey')) }
              : {}),
          },
    );
    values.delete('password');
    values.delete('cardNumber');
    values.delete('authenticatorKey');
    clearVaultSecret(form.current);
    const controller = new AbortController();
    request.current = controller;
    const current = () =>
      active.current && !controller.signal.aborted && request.current === controller;
    setSaving(true);
    setError('');
    try {
      const pending = api<VaultEntry>('/api/vault', {
        method: 'POST',
        body,
        cache: 'no-store',
        signal: controller.signal,
      });
      body = '';
      const entry = await pending;
      if (!current()) return false;
      if (entry.kind !== kind) throw new Error(uiText('common.unexpected_item'));
      form.current?.reset();
      setDirty(false);
      onSaved(entry.kind === 'login' ? { ...entry, username } : entry);
      return true;
    } catch (error) {
      if (current())
        setError(
          error instanceof ApiError
            ? error.message
            : kind === 'card'
              ? uiText('vault.this_card_could_not_be_2')
              : uiText('vault.this_login_could_not_be_2'),
        );
      return false;
    } finally {
      body = '';
      if (current()) {
        request.current = null;
        setSaving(false);
      }
    }
  }

  return (
    <>
      <div className="vault-hero vault-add-heading">
        <span className="vault-hero-icon" aria-hidden="true">
          {kind === 'card' ? <CreditCard size={48} /> : <Globe size={48} />}
        </span>
        <VaultTitle>
          {kind === 'card' ? uiText('vault.new_payment_card') : uiText('common.new_login')}
        </VaultTitle>
      </div>
      <form
        id={formId}
        ref={form}
        onSubmit={(event) => void submit(event)}
        onInput={(event) => setDirty(filled(event.currentTarget))}
        className="vault-inset vault-add-form"
        autoComplete="off"
      >
        <VaultFields kind={kind} disabled={saving} />
        <div className="vault-form-actions">
          <Button type="button" variant="ghost" disabled={saving} onClick={onCancel}>
            {uiText('common.cancel')}
          </Button>
          <Button type="submit" disabled={saving}>
            {saving ? uiText('common.saving') : uiText('common.save_2')}
          </Button>
        </div>
      </form>
      {error && <Notice>{error}</Notice>}
    </>
  );
}
