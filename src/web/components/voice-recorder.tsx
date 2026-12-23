import { Tooltip } from './tooltip';
import { useEffect, useRef, useState, type ReactNode } from 'react';
import { Popover } from '@base-ui/react/popover';
import type { useVoiceRecorder } from '../hooks/use-voice-recorder';
import { Button, keepFocusInside, Notice, PopoverPositioner, PopoverRoot } from './ui';
import { errorMessage } from '../lib/api';
import { deferred } from '../lib/deferred';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

const microphoneMenu = deferred(() => import('./microphone-menu'));
export const preloadMicrophoneMenu = microphoneMenu.preload;

export function MicrophonePicker({
  recorder,
  disabled,
  triggerDisabled,
  hint,
  shortcut,
  children,
  setup,
  setupOpen = false,
  onSetupOpenChange,
}: {
  recorder: ReturnType<typeof useVoiceRecorder>;
  disabled: boolean;
  triggerDisabled: boolean;
  hint: string;
  shortcut?: string;
  children: ReactNode;
  setup?: ReactNode;
  setupOpen?: boolean;
  onSetupOpenChange?(open: boolean): void;
}) {
  useInterfaceLanguage();
  const [open, setOpen] = useState(false);
  const anchor = useRef<HTMLSpanElement>(null);
  const restoreSetupFocus = useRef(true);
  const awaitSelected = useRef(false);
  const currentlyDisabled = useRef(disabled);
  currentlyDisabled.current = disabled;
  const recordButton = () => anchor.current?.querySelector('button');
  const [mounted, setMounted] = useState(false);
  const [failure, setFailure] = useState('');
  const Loaded = microphoneMenu.useDeferred(mounted, (cause) => {
    setMounted(false);
    setOpen(false);
    setFailure(errorMessage(cause));
  });
  function changeOpen(value: boolean) {
    awaitSelected.current = value;
    if (value) {
      setMounted(true);
      setFailure('');
    }
    setOpen(value);
    if (value) void recorder.refreshMicrophones();
    else recorder.cancelMicrophoneDiscovery();
  }
  useEffect(() => {
    if (disabled) changeOpen(false);
  }, [disabled]);
  useEffect(() => {
    if (setupOpen) changeOpen(false);
  }, [setupOpen]);
  useEffect(() => {
    if (!triggerDisabled && document.activeElement === anchor.current)
      anchor.current?.querySelector<HTMLButtonElement>('button:not(:disabled)')?.focus();
  }, [triggerDisabled]);
  useEffect(() => () => recorder.cancelMicrophoneDiscovery(), []);
  return (
    <>
      <Tooltip content={hint} shortcut={shortcut} disabled={open || setupOpen}>
        <span
          ref={anchor}
          className="composer-microphone tooltip-disabled-trigger"
          tabIndex={triggerDisabled ? 0 : undefined}
          aria-label={triggerDisabled ? hint : undefined}
          onContextMenu={(event) => {
            if (disabled) return;
            event.preventDefault();
            onSetupOpenChange?.(false);
            changeOpen(true);
          }}
          onKeyDown={(event) => {
            if (
              !disabled &&
              (event.key === 'ContextMenu' ||
                (event.shiftKey && event.key === 'F10') ||
                (event.altKey && event.key === 'ArrowDown'))
            ) {
              event.preventDefault();
              onSetupOpenChange?.(false);
              changeOpen(true);
            }
          }}
        >
          {children}
        </span>
      </Tooltip>
      {mounted && Loaded && (
        <Loaded.MicrophoneMenu
          recorder={recorder}
          open={open}
          onOpenChange={changeOpen}
          anchor={anchor}
          control={recordButton}
          restoreFocus={() => !currentlyDisabled.current}
          awaitSelected={awaitSelected}
        />
      )}
      {failure && <Notice kind="error">{failure}</Notice>}
      <PopoverRoot
        open={setupOpen}
        onOpenChange={(value, details) => {
          if (!value && (details.reason === 'outside-press' || details.reason === 'focus-out'))
            restoreSetupFocus.current = false;
          onSetupOpenChange?.(value);
        }}
      >
        <Popover.Portal>
          <PopoverPositioner
            className="microphone-setup-positioner"
            anchor={anchor}
            align="end"
            side="top"
            sideOffset={8}
            collisionPadding={12}
          >
            <Popover.Popup
              className="microphone-setup"
              data-analytics-private
              aria-label={uiText('common.audio_2')}
              initialFocus={() => {
                restoreSetupFocus.current = true;
                return true;
              }}
              finalFocus={() =>
                restoreSetupFocus.current && !currentlyDisabled.current
                  ? (recordButton() ?? false)
                  : false
              }
              onKeyDown={keepFocusInside}
            >
              {setup}
            </Popover.Popup>
          </PopoverPositioner>
        </Popover.Portal>
      </PopoverRoot>
    </>
  );
}

export function VoiceSetup({ error, onRetry }: { error: string; onRetry(): void }) {
  useInterfaceLanguage();
  return (
    <div className="voice-setup">
      <p role="alert">{error}</p>
      <Button type="button" size="sm" onClick={onRetry}>
        {uiText('common.try')}
      </Button>
    </div>
  );
}
