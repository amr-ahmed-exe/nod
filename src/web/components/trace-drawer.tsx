import { useEffect, useState } from 'react';
import { api, errorMessage } from '../lib/api';
import { Button } from './ui';
import { X } from './icons';
import './trace-drawer.css';

interface TraceTool {
  name: string;
  description: string;
}

interface TraceMessage {
  role: string;
  text: string;
}

interface TraceCall {
  tool: string;
  arguments: string;
  result: string;
  isError: boolean;
}

interface ModelCall {
  provider: string | null;
  model: string | null;
  switchedFrom: string | null;
  startedAt: string;
  endedAt: string;
  systemPrompt: string;
  tools: TraceTool[];
  messages: TraceMessage[];
  calls: TraceCall[];
  output: { text: string | null; thinking: string | null };
  usage: {
    inputTokens: number;
    outputTokens: number;
    totalTokens: number;
    costUsd: number | null;
  };
  stopReason: string;
  error: string | null;
}

interface TurnTrace {
  turn: {
    id: string;
    threadId: string;
    botId: string;
    source: string;
    status: string;
    prompt: string;
    startedAt: string;
    finishedAt: string;
    durationMs: number;
  };
  calls: ModelCall[];
  steps: Array<{ id: string; type: string; summary: string }>;
}

export function TraceDrawer({ turnId, onClose }: { turnId: string; onClose(): void }) {
  const [trace, setTrace] = useState<TurnTrace | null>(null);
  const [error, setError] = useState('');

  useEffect(() => {
    const controller = new AbortController();
    setTrace(null);
    setError('');
    api<TurnTrace>(`/api/turns/${encodeURIComponent(turnId)}/trace`, {
      signal: controller.signal,
    })
      .then((value) => {
        if (!controller.signal.aborted) setTrace(value);
      })
      .catch((cause) => {
        if (!controller.signal.aborted) setError(errorMessage(cause));
      });
    return () => controller.abort();
  }, [turnId]);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') onClose();
    };
    document.addEventListener('keydown', onKey);
    return () => document.removeEventListener('keydown', onKey);
  }, [onClose]);

  const call = trace?.calls[0];
  return (
    <aside className="trace-drawer" aria-label="Turn trace">
      <header className="trace-header">
        <div>
          <strong>Turn trace</strong>
          <span className="trace-id">{turnId.slice(0, 8)}</span>
        </div>
        <Button
          variant="ghost"
          size="icon"
          title="Close trace"
          aria-label="Close trace"
          onClick={onClose}
        >
          <X size={16} aria-hidden="true" />
        </Button>
      </header>
      <div className="trace-body">
        {error && <p className="trace-error">{error}</p>}
        {!trace && !error && <p className="trace-empty">Loading the turn.</p>}
        {trace && (
          <>
            <div className="trace-facts">
              <span data-status={trace.turn.status}>{trace.turn.status}</span>
              <span>{trace.turn.source}</span>
              {call?.model && <span>{call.model}</span>}
              <span>{(trace.turn.durationMs / 1000).toFixed(1)} s</span>
              {call && call.usage.totalTokens > 0 && (
                <span>
                  {call.usage.inputTokens} in / {call.usage.outputTokens} out
                  {call.usage.costUsd !== null && ` / $${call.usage.costUsd.toFixed(4)}`}
                </span>
              )}
            </div>
            <section className="trace-section">
              <h3>Prompt</h3>
              <pre dir="auto">{trace.turn.prompt}</pre>
            </section>
            {call && (
              <>
                <details className="trace-section">
                  <summary>System prompt</summary>
                  <pre dir="auto">{call.systemPrompt}</pre>
                </details>
                <section className="trace-section">
                  <h3>Model saw {call.messages.length} earlier messages</h3>
                  {call.messages.length === 0 && <p>Nothing earlier in this chat.</p>}
                  {call.messages.map((message, index) => (
                    <pre className="trace-message" dir="auto" key={`${message.role}-${index}`}>
                      {message.role}: {message.text}
                    </pre>
                  ))}
                </section>
                <section className="trace-section">
                  <h3>Tools offered</h3>
                  <p className="trace-tools">
                    {call.tools.length ? call.tools.map((tool) => tool.name).join(', ') : 'None'}
                  </p>
                </section>
                <section className="trace-section">
                  <h3>Tool calls</h3>
                  {call.calls.length === 0 && <p>No tool calls.</p>}
                  {call.calls.map((item, index) => (
                    <details key={`${item.tool}-${index}`} data-error={item.isError || undefined}>
                      <summary>{item.tool}</summary>
                      <pre dir="auto">{item.arguments}</pre>
                      <pre dir="auto">{item.result}</pre>
                    </details>
                  ))}
                </section>
                <section className="trace-section">
                  <h3>Reply</h3>
                  <pre dir="auto">{call.output.text}</pre>
                  {call.output.thinking && (
                    <>
                      <h4>Thinking</h4>
                      <pre dir="auto">{call.output.thinking}</pre>
                    </>
                  )}
                </section>
                {call.error && (
                  <section className="trace-section">
                    <h3>Error</h3>
                    <pre dir="auto">{call.error}</pre>
                  </section>
                )}
              </>
            )}
          </>
        )}
      </div>
    </aside>
  );
}
