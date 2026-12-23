import { Menu } from '@base-ui/react/menu';
import type { RefObject } from 'react';
import { Check, Copy, CornerUpLeft, SmilePlus } from './common-icons';
import { ActionMenuItem, ActionMenuPopup, focusMenuItem, useActionMenu } from './action-menu';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

export function MessageMenu({
  open,
  compact,
  anchor,
  control,
  restoreFocus,
  onClose,
  onReply,
  onReact,
  onCopy,
  reacting,
  copied,
}: {
  open: boolean;
  compact: boolean;
  anchor: Menu.Positioner.Props['anchor'] | RefObject<HTMLElement | null>;
  control(): HTMLElement | null;
  restoreFocus(): boolean;
  onClose(): void;
  onReply?(): void;
  onReact?(keyboard: boolean, box: DOMRect | undefined): void;
  onCopy?(markdown?: boolean): void;
  reacting: boolean;
  copied: boolean;
}) {
  useInterfaceLanguage();
  const menu = useActionMenu({
    open,
    onOpenChange(next) {
      if (!next) onClose();
    },
    control,
    restoreFocus,
    onOpened: (popup) =>
      focusMenuItem(popup.querySelector<HTMLElement>('[role^="menuitem"]:not([data-disabled])')),
  });
  return (
    <Menu.Root {...menu.root}>
      <ActionMenuPopup
        menu={menu}
        label={uiText('common.message_5')}
        className="chat-message-menu"
        anchor={anchor}
        align="start"
        sideOffset={0}
      >
        {onReply && (
          <ActionMenuItem onClick={onReply}>
            <CornerUpLeft size={16} aria-hidden="true" />
            {uiText('common.reply')}
          </ActionMenuItem>
        )}
        {onReact && (
          <ActionMenuItem
            disabled={reacting}
            onClick={(event) =>
              onReact(event.detail === 0, menu.popup.ref.current?.getBoundingClientRect())
            }
          >
            <SmilePlus size={16} aria-hidden="true" />
            {uiText('common.react')}
          </ActionMenuItem>
        )}
        {onCopy && (
          <>
            <ActionMenuItem onClick={() => onCopy()}>
              {copied ? (
                <Check size={16} aria-hidden="true" />
              ) : (
                <Copy size={16} aria-hidden="true" />
              )}
              {uiText('common.copy')}
            </ActionMenuItem>
            {!compact && (
              <ActionMenuItem onClick={() => onCopy(true)}>
                <Copy size={16} aria-hidden="true" />
                {uiText('common.copy_5')}
              </ActionMenuItem>
            )}
          </>
        )}
      </ActionMenuPopup>
    </Menu.Root>
  );
}
