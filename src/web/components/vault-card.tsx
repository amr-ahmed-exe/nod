import { useEffect, useState } from 'react';
import type { VaultActivity } from '../../shared/contracts';
import { api, errorMessage } from '../lib/api';
import { VaultActivityPages } from './vault-activity';
import { Notice } from './ui';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

export function VaultCardPayments({ cardId }: { cardId: string }) {
  useInterfaceLanguage();
  const [activity, setActivity] = useState<VaultActivity | null>(null);
  const [error, setError] = useState('');
  useEffect(() => {
    const controller = new AbortController();
    void api<VaultActivity>(`/api/vault/activity?item=${encodeURIComponent(cardId)}`, {
      signal: controller.signal,
    })
      .then(setActivity)
      .catch((cause) => {
        if (!controller.signal.aborted) setError(errorMessage(cause));
      });
    return () => controller.abort();
  }, [cardId]);

  return (
    <>
      {error && <Notice>{error}</Notice>}
      {activity?.entries.length ? (
        <section className="vault-site-activity" aria-label={uiText('common.payments')}>
          <div className="statement">
            <VaultActivityPages activity={activity} item={cardId} />
          </div>
        </section>
      ) : null}
    </>
  );
}
