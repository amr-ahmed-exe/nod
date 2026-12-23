import { Menu } from '@base-ui/react/menu';
import { useEffect, type RefObject } from 'react';
import type { useVoiceRecorder } from '../hooks/use-voice-recorder';
import { Check, LoaderCircle, Mic } from './common-icons';
import { ActionMenuItem, ActionMenuPopup, focusMenuItem, useActionMenu } from './action-menu';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

export function MicrophoneMenu({
  recorder,
  open,
  onOpenChange: changeOpen,
  anchor,
  control,
  restoreFocus,
  awaitSelected,
}: {
  recorder: ReturnType<typeof useVoiceRecorder>;
  open: boolean;
  onOpenChange(open: boolean): void;
  anchor: RefObject<HTMLSpanElement | null>;
  control(): HTMLElement | null | undefined;
  restoreFocus(): boolean;
  awaitSelected: RefObject<boolean>;
}) {
  useInterfaceLanguage();
  const selected = recorder.microphones.find((device) => device.deviceId === recorder.microphoneId);
  const microphoneAccess = recorder.microphoneAccess;
  const choices = microphoneAccess
    ? [
        { id: '', label: uiText('common.system') },
        ...recorder.microphones.map((device, index) => ({
          id: device.deviceId,
          label: device.label || uiText('common.microphone', { index: index + 1 }),
        })),
      ]
    : [];
  const menu = useActionMenu({
    open,
    onOpenChange: changeOpen,
    control,
    restoreFocus,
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
  return (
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
            aria-label={uiText('voice.allow')}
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
            {recorder.discovering ? uiText('voice.waiting') : uiText('voice.allow')}
          </ActionMenuItem>
        )}
        {recorder.microphoneFailure && <p role="alert">{recorder.microphoneFailure}</p>}
      </ActionMenuPopup>
    </Menu.Root>
  );
}
