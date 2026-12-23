import { lazy, Suspense, useEffect, useId, useRef, useState } from 'react';
import { Meter } from '@base-ui/react/meter';
import type { useVoiceRecorder } from '../hooks/use-voice-recorder';
import { LoaderCircle, Pause, Play, Trash2, X } from './common-icons';
import { Tooltip } from './tooltip';
import { Button } from './ui';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

function recordingTime(milliseconds: number) {
  const seconds = Math.floor(milliseconds / 1000);
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`;
}

function RecordingWaveform({ levels, progress = 1 }: { levels: number[]; progress?: number }) {
  const clip = useId();
  const bars = Array.from({ length: 64 }, (_, index) => {
    const start = Math.floor((index * levels.length) / 64);
    const end = Math.max(start + 1, Math.floor(((index + 1) * levels.length) / 64));
    const peak = Math.max(0.12, Math.sqrt(Math.min(1, Math.max(0, ...levels.slice(start, end)))));
    return (
      <rect key={index} x={index * 5} y={16 - peak * 14} width="3" height={peak * 28} rx="1.5" />
    );
  });
  return (
    <svg viewBox="0 0 320 32" preserveAspectRatio="none" aria-hidden="true">
      <defs>
        <clipPath id={clip}>
          <rect width={320 * progress} height="32" />
        </clipPath>
      </defs>
      <g className="recording-waveform-base">{bars}</g>
      <g className="recording-waveform-progress" clipPath={`url(#${clip})`}>
        {bars}
      </g>
    </svg>
  );
}

const RecordingSeek = lazy(() => import('./recording-seek'));

function RecordingPreview({
  recording,
  sending,
  levels,
}: {
  recording: NonNullable<ReturnType<typeof useVoiceRecorder>['recording']>;
  sending: boolean;
  levels: number[];
}) {
  useInterfaceLanguage();
  const audio = useRef<HTMLAudioElement>(null);
  const playButton = useRef<HTMLButtonElement>(null);
  const [playing, setPlaying] = useState(false);
  const [waiting, setWaiting] = useState(false);
  const [failed, setFailed] = useState(false);
  const [current, setCurrent] = useState(0);
  const [duration, setDuration] = useState(recording.duration / 1000);
  const timeLabel = uiText('voice.of', {
    current: recordingTime(current * 1000),
    duration: recordingTime(Math.ceil(duration) * 1000),
  });
  const progress = duration ? Math.min(1, current / duration) : 0;
  useEffect(() => {
    const element = audio.current;
    if (element) element.src = recording.url;
    playButton.current?.focus();
    return () => {
      element?.pause();
      element?.removeAttribute('src');
      element?.load();
    };
  }, []);
  useEffect(() => {
    if (sending) audio.current?.pause();
  }, [sending]);
  function pause() {
    setPlaying(false);
    setWaiting(false);
  }
  return (
    <div className="recording-preview" role="group" aria-label={uiText('common.preview_recording')}>
      <audio
        ref={audio}
        src={recording.url}
        preload="metadata"
        onDurationChange={(event) => {
          const value = event.currentTarget.duration;
          if (Number.isFinite(value) && value > 0) setDuration(value);
        }}
        onPlay={(event) => {
          document.querySelectorAll('audio').forEach((other) => {
            if (other !== event.currentTarget) other.pause();
          });
          setPlaying(true);
        }}
        onPlaying={() => setWaiting(false)}
        onWaiting={() => setWaiting(true)}
        onPause={pause}
        onEnded={() => {
          pause();
          setCurrent(Math.ceil(duration));
        }}
        onTimeUpdate={(event) => setCurrent(event.currentTarget.currentTime)}
        onError={() => {
          pause();
          setFailed(true);
        }}
      />
      <button
        ref={playButton}
        type="button"
        className="audio-player-play"
        aria-label={playing ? uiText('common.pause_recording') : uiText('common.play_recording')}
        disabled={sending}
        onClick={() => {
          const element = audio.current;
          if (!element) return;
          if (!element.paused) {
            element.pause();
            return;
          }
          setFailed(false);
          setWaiting(true);
          if (element.error) element.load();
          if (element.ended || element.currentTime >= duration) element.currentTime = 0;
          void element.play().catch(() => {
            if (audio.current !== element) return;
            pause();
            setFailed(true);
          });
        }}
      >
        {waiting ? (
          <LoaderCircle size={20} className="spin" />
        ) : playing ? (
          <Pause size={20} fill="currentColor" />
        ) : (
          <Play size={20} solid />
        )}
      </button>
      <Tooltip
        content={`${recordingTime(current * 1000)} / ${recordingTime(Math.ceil(duration) * 1000)}`}
      >
        <span className="recording-preview-time" aria-label={timeLabel}>
          {recordingTime((current > 0 || playing ? current : Math.ceil(duration)) * 1000)}
        </span>
      </Tooltip>
      <Suspense
        fallback={
          <div className="recording-preview-position" aria-busy="true">
            <RecordingWaveform levels={levels} progress={progress} />
          </div>
        }
      >
        <RecordingSeek
          current={current}
          duration={duration}
          disabled={sending || !duration || failed}
          label={timeLabel}
          onSeek={(value) => {
            if (!audio.current) return;
            audio.current.currentTime = value;
            setCurrent(audio.current.currentTime);
          }}
        >
          <RecordingWaveform levels={levels} progress={progress} />
        </RecordingSeek>
      </Suspense>
      {failed && <p role="alert">{uiText('voice.preview_unavailable_you_can_still')}</p>}
    </div>
  );
}

export function VoiceRecorder({
  recorder,
  sending,
  preparing = false,
  progress,
  onCancel,
  onDiscard,
}: {
  recorder: ReturnType<typeof useVoiceRecorder>;
  sending: boolean;
  preparing?: boolean;
  progress?: number;
  onCancel?(): void;
  onDiscard(): void;
}) {
  useInterfaceLanguage();
  const discardButton = useRef<HTMLButtonElement>(null);
  const sampledAt = useRef(-1);
  const [levels, setLevels] = useState<number[]>([]);
  const { phase, recording, elapsed, level } = recorder;
  const preview = phase === 'preview' && recording && !sending;
  useEffect(() => {
    if (phase === 'requesting') discardButton.current?.focus();
  }, [phase]);
  useEffect(() => {
    if (phase !== 'recording' || elapsed === sampledAt.current) return;
    const restart = elapsed < sampledAt.current;
    sampledAt.current = elapsed;
    setLevels((current) =>
      elapsed === 0 ? [] : [...(restart ? [] : current), level].slice(-3000),
    );
  }, [phase, elapsed, level]);
  if (phase === 'idle') return null;
  return (
    <section
      className="voice-recorder voice-recorder-inline"
      aria-label={uiText('common.audio_message')}
      data-analytics-private
    >
      <div className="voice-recorder-bar">
        {preview ? (
          <RecordingPreview
            key={recording.url}
            recording={recording}
            sending={sending}
            levels={levels}
          />
        ) : phase === 'recording' ? (
          <div className="voice-recorder-input">
            <span className="voice-recorder-dot" aria-hidden="true" />
            <span
              className="voice-recorder-time"
              role="timer"
              aria-label={uiText('common.recording_duration')}
            >
              {recordingTime(elapsed)}
            </span>
            <Meter.Root
              className="voice-recorder-level"
              aria-label={uiText('voice.microphone_input_level')}
              value={Math.round(level * 100)}
            >
              <RecordingWaveform levels={[...Array<number>(64).fill(0), ...levels].slice(-64)} />
            </Meter.Root>
          </div>
        ) : (
          <div className="voice-recorder-status" role="status">
            <LoaderCircle size={16} className="spin" />
            <span>
              {phase === 'requesting'
                ? uiText('voice.waiting_for_microphone')
                : preparing
                  ? `Preparing audio messages${progress === undefined ? '…' : ` · ${progress}%`}`
                  : sending
                    ? uiText('common.sending')
                    : uiText('common.preparing_audio')}
            </span>
          </div>
        )}
        <div className="voice-recorder-actions">
          <Button
            ref={discardButton}
            type="button"
            variant="ghost"
            size="icon"
            aria-label={
              preparing
                ? uiText('common.cancel_sending')
                : phase === 'requesting'
                  ? uiText('common.cancel_recording')
                  : uiText('common.discard_recording')
            }
            title={
              preparing
                ? uiText('common.cancel_sending')
                : phase === 'requesting'
                  ? uiText('common.cancel_recording')
                  : uiText('common.discard_recording')
            }
            onClick={preparing ? onCancel : onDiscard}
            disabled={sending && !preparing}
          >
            {preparing ? <X size={16} /> : <Trash2 size={16} />}
          </Button>
        </div>
      </div>
      {preview && recorder.notice && <p>{recorder.notice}</p>}
    </section>
  );
}
