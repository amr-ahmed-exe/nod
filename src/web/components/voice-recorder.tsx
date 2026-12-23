import { Tooltip } from './tooltip';
import { useEffect, useRef, useState, type ReactNode } from 'react';
import { Menu } from '@base-ui/react/menu';
import { Popover } from '@base-ui/react/popover';
import type { useVoiceRecorder } from '../hooks/use-voice-recorder';
import { Check, LoaderCircle, Mic } from './common-icons';
import { Button, keepFocusInside, PopoverPositioner, PopoverRoot } from './ui';
import { ActionMenuItem, ActionMenuPopup, focusMenuItem, useActionMenu } from './action-menu';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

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
  const selected = recorder.microphones.find((device) => device.deviceId === recorder.microphoneId);
  const microphoneAccess = recorder.microphoneAccess;
  const choices = microphoneAccess
    ? [
        { id: '', label: uiText('common.system_default') },
        ...recorder.microphones.map((device, index) => ({
          id: device.deviceId,
          label: device.label || uiText('common.microphone', { index: index + 1 }),
        })),
      ]
    : [];
  const recordButton = () => anchor.current?.querySelector('button');
  function changeOpen(value: boolean) {
    awaitSelected.current = value;
    setOpen(value);
    if (value) void recorder.refreshMicrophones();
    else recorder.cancelMicrophoneDiscovery();
  }
  const menu = useActionMenu({
    open,
    onOpenChange: changeOpen,
    control: recordButton,
    restoreFocus: () => !currentlyDisabled.current,
    onOpened(popup) {
      focusMenuItem(
        popup.querySelector<HTMLElement>('[aria-checked="true"], [data-allow-microphone]'),
      );
      if (microphoneAccess && (!recorder.microphoneId || selected)) awaitSelected.current = false;
    },
  });
  const stopWaiting = () => {
    awaitSelected.current = false;
  };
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
  useEffect(() => {
    const popup = menu.popup.ref.current;
    if (
      !open ||
      !awaitSelected.current ||
      !microphoneAccess ||
      (recorder.microphoneId && !selected) ||
      !popup ||
      (!popup.contains(document.activeElement) && document.activeElement !== document.body)
    )
      return;
    awaitSelected.current = false;
    focusMenuItem(popup.querySelector<HTMLElement>('[aria-checked="true"]'));
  }, [open, recorder.microphoneId, selected?.deviceId, microphoneAccess]);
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
      <Menu.Root {...menu.root}>
        <ActionMenuPopup
          menu={menu}
          label={uiText('common.microphone_2')}
          className="microphone-picker"
          anchor={anchor}
          side="top"
          data-analytics-private
          onKeyDown={stopWaiting}
          onPointerDownCapture={stopWaiting}
          onWheelCapture={stopWaiting}
        >
          <p className="microphone-picker-heading">{uiText('common.microphone_2')}</p>
          {choices.map((choice) => (
            <ActionMenuItem
              key={choice.id}
              aria-label={choice.label}
              checked={choice.id === (selected?.deviceId ?? '')}
              onClick={() => {
                recorder.selectMicrophone(choice.id);
                changeOpen(false);
              }}
            >
              <span>{choice.label}</span>
              {choice.id === (selected?.deviceId ?? '') && <Check size={14} aria-hidden="true" />}
            </ActionMenuItem>
          ))}
          {!microphoneAccess && (
            <ActionMenuItem
              data-allow-microphone
              aria-label={uiText('voice.allow_microphone_access')}
              aria-disabled={recorder.discovering}
              onClick={() => {
                awaitSelected.current = true;
                void recorder.discoverMicrophones();
              }}
            >
              {recorder.discovering ? (
                <LoaderCircle size={14} className="spin" />
              ) : (
                <Mic size={14} />
              )}
              {recorder.discovering
                ? uiText('voice.waiting_for_permission')
                : uiText('voice.allow_microphone_access')}
            </ActionMenuItem>
          )}
          {recorder.microphoneFailure && <p role="alert">{recorder.microphoneFailure}</p>}
        </ActionMenuPopup>
      </Menu.Root>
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
              aria-label={uiText('common.audio_messages')}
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
        {uiText('common.try_again')}
      </Button>
    </div>
  );
}
