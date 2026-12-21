import { useEffect, useState } from 'react';
import { chatText, useChatLanguage } from '../../lib/chat-language';
import {
  desktopRuntimeAvailable,
  desktopStatus,
  subscribeDesktopStatus,
  type DesktopStatus,
} from '../../lib/desktop';

export function runtimeProgress(status: DesktopStatus | undefined) {
  const runtime = status?.runtime;
  if (!runtime || runtime.phase === 'error' || status?.phase === 'error') return undefined;
  if (runtime.phase === 'ready') return { ready: true as const };
  const fraction = Number.isFinite(runtime.progress) ? (runtime.progress as number) : undefined;
  const seconds = Number.isFinite(runtime.secondsLeft)
    ? (runtime.secondsLeft as number)
    : undefined;
  return {
    ready: false as const,
    percent:
      fraction === undefined ? undefined : Math.round(Math.min(1, Math.max(0, fraction)) * 100),
    minutes: seconds === undefined ? undefined : Math.max(1, Math.ceil(seconds / 60)),
  };
}

export function RuntimeProgress() {
  const language = useChatLanguage();
  const [status, setStatus] = useState<DesktopStatus>();
  const local = desktopRuntimeAvailable();
  useEffect(() => {
    if (!local) return;
    let received = false;
    const stop = subscribeDesktopStatus((value) => {
      received = true;
      setStatus(value);
    });
    void desktopStatus()
      ?.then((value) => {
        if (!received) setStatus(value);
      })
      .catch(() => {});
    return stop;
  }, [local]);
  const progress = local ? runtimeProgress(status) : undefined;
  if (!progress) return null;
  const detail = progress.ready
    ? undefined
    : [
        progress.percent === undefined ? undefined : `${progress.percent}%`,
        progress.minutes === undefined
          ? undefined
          : chatText(language, 'setup.runtime_left', { minutes: progress.minutes }),
      ]
        .filter(Boolean)
        .join(' · ');
  return (
    <div
      className="ob-runtime"
      role="status"
      dir={language === 'ar' ? 'rtl' : 'ltr'}
      data-ready={progress.ready}
    >
      <span>
        {chatText(language, progress.ready ? 'setup.runtime_ready' : 'setup.runtime_preparing')}
      </span>
      {!progress.ready && progress.percent !== undefined && (
        <span className="ob-runtime-bar" aria-hidden="true">
          <span style={{ width: `${progress.percent}%` }} />
        </span>
      )}
      {detail && <span>{detail}</span>}
    </div>
  );
}
