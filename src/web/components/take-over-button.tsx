import { useEffect, useState } from 'react';
import { errorMessage, post } from '../lib/api';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';
import { Button } from './ui';

export function TakeOverButton({
  threadId,
  working,
  onError,
}: {
  threadId: string;
  working: boolean;
  onError(message: string): void;
}) {
  useInterfaceLanguage();
  const [sending, setSending] = useState(false);
  const [pausing, setPausing] = useState(false);
  useEffect(() => {
    if (!working) setPausing(false);
  }, [working]);
  async function takeOver() {
    setSending(true);
    onError('');
    try {
      const reply = await post<{ pausing: boolean }>('/api/browser-handoff/start', { threadId });
      setPausing(reply.pausing);
    } catch (cause) {
      onError(errorMessage(cause));
    } finally {
      setSending(false);
    }
  }
  return (
    <Button
      variant="outline"
      size="sm"
      className="browser-take-over"
      disabled={sending || pausing}
      onClick={() => void takeOver()}
    >
      {uiText(pausing ? 'browser.taking_over' : 'browser.take_over')}
    </Button>
  );
}
