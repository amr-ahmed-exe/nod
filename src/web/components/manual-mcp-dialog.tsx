import { useEffect, useRef, useState, type FormEvent } from 'react';
import { Link2 } from './icons';
import { api, errorMessage } from '../lib/api';
import {
  Button,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogTitle,
  Field,
  Input,
  Notice,
} from './ui';
import Select from './select';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

const authOptions = [
  {
    value: 'oauth',
    get label() {
      return uiText('apps.browser_sign_in');
    },
  },
  {
    value: 'bearer',
    get label() {
      return uiText('apps.access_token');
    },
  },
  {
    value: 'x-api-key',
    get label() {
      return uiText('common.api_key');
    },
  },
];

export function ManualMcpDialog({
  onClose,
  onCreated,
  returnFocus,
}: {
  onClose(): void;
  onCreated(id: string): void;
  returnFocus(): HTMLElement | null;
}) {
  useInterfaceLanguage();
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState('');
  const [auth, setAuth] = useState('oauth');
  const request = useRef<AbortController | null>(null);
  const continuing = useRef(false);
  useEffect(() => () => request.current?.abort(), []);

  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (request.current) return;
    const values = new FormData(event.currentTarget);
    const controller = new AbortController();
    request.current = controller;
    setSaving(true);
    setError('');
    try {
      const result = await api<{ id: string }>('/api/apps/mcp', {
        method: 'POST',
        body: JSON.stringify(Object.fromEntries(values)),
        signal: controller.signal,
      });
      if (controller.signal.aborted) return;
      continuing.current = true;
      onCreated(result.id);
    } catch (cause) {
      if (!controller.signal.aborted) setError(errorMessage(cause));
    } finally {
      if (request.current === controller) request.current = null;
      if (!controller.signal.aborted) setSaving(false);
    }
  }

  return (
    <Dialog open onOpenChange={(open) => !open && !saving && onClose()}>
      <DialogContent
        className="app-discovery-dialog"
        aria-busy={saving}
        finalFocus={() => (continuing.current ? false : (returnFocus() ?? false))}
      >
        <div className="app-discovery-heading">
          <span className="app-discovery-logo">
            <Link2 size={24} aria-hidden="true" />
          </span>
          <div>
            <DialogTitle>{uiText('apps.add_mcp')}</DialogTitle>
            <DialogDescription>{uiText('apps.add_mcp_hint')}</DialogDescription>
          </div>
        </div>
        <form onSubmit={(event) => void submit(event)} autoComplete="off">
          <Field label={uiText('common.name')}>
            <Input
              name="name"
              placeholder={uiText('apps.workspace_name')}
              required
              maxLength={80}
              disabled={saving}
            />
          </Field>
          <Field label={uiText('apps.server_url')}>
            <Input
              name="endpoint"
              placeholder="https://example.com/mcp"
              required
              maxLength={2048}
              spellCheck={false}
              disabled={saving}
            />
          </Field>
          <Field label={uiText('apps.authentication')}>
            <Select
              className="input"
              name="auth"
              options={authOptions}
              value={auth}
              onValueChange={setAuth}
              disabled={saving}
            />
          </Field>
          {error && <Notice>{error}</Notice>}
          <Button type="submit" disabled={saving}>
            {saving ? uiText('apps.checking_server') : uiText('common.continue')}
          </Button>
        </form>
      </DialogContent>
    </Dialog>
  );
}
