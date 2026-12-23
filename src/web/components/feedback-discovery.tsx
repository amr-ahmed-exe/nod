import { useId, useRef } from 'react';
import { Popover } from '@base-ui/react/popover';
import { Bug, X } from './common-icons';
import { BrandMark } from './brand';
import { Button, PopoverPositioner } from './ui';
import { useUnmountOnClose } from './unmount-on-close';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

export function FeedbackLauncher({
  onFeedback,
  onDismissDiscovery,
}: {
  onFeedback(): void;
  onDismissDiscovery?(): void;
}) {
  useInterfaceLanguage();
  const launcher = useRef<HTMLButtonElement>(null);
  const hint = useRef<HTMLDivElement>(null);
  const title = useId();
  const description = useId();
  const shown = !!onDismissDiscovery;
  const actions = useUnmountOnClose(shown);

  return (
    <>
      <Button
        ref={launcher}
        id="feedback-launcher"
        type="button"
        variant="ghost"
        size="icon"
        className="chat-report-button"
        aria-label={uiText('common.report_bug')}
        title={uiText('common.report_bug')}
        aria-describedby={shown ? description : undefined}
        data-discovery={shown || undefined}
        onClick={() => {
          launcher.current?.focus({ preventScroll: true });
          onFeedback();
        }}
      >
        <Bug size={16} aria-hidden="true" />
      </Button>
      <Popover.Root
        open={shown}
        actionsRef={actions}
        onOpenChange={(open, details) => {
          details.cancel();
          details.allowPropagation();
          if (open || details.reason !== 'escape-key' || details.event.defaultPrevented) return;
          const active = document.activeElement;
          if (!hint.current?.contains(active) && active !== launcher.current) return;
          if (document.querySelector('[role="dialog"], [role="alertdialog"], dialog[open]')) return;
          if (hint.current?.contains(active)) launcher.current?.focus({ preventScroll: true });
          onDismissDiscovery?.();
        }}
      >
        <Popover.Portal>
          <PopoverPositioner
            className="feedback-discovery-positioner"
            anchor={launcher}
            align="end"
            sideOffset={6}
            collisionPadding={12}
            arrowPadding={11}
          >
            <Popover.Popup
              ref={hint}
              render={<aside />}
              role="complementary"
              aria-labelledby={title}
              className="feedback-discovery-hint"
              initialFocus={false}
              finalFocus={false}
            >
              <Popover.Arrow className="feedback-discovery-arrow" />
              <div className="feedback-discovery-heading">
                <BrandMark small />
                <h2 id={title}>{uiText('shell.help_shape_nod')}</h2>
              </div>
              <p id={description}>{uiText('shell.tell_us_whats_working_what')}</p>
              <button
                type="button"
                className="feedback-discovery-dismiss"
                aria-label={uiText('shell.dismiss_feedback_hint')}
                onClick={() => {
                  onDismissDiscovery?.();
                  launcher.current?.focus({ preventScroll: true });
                }}
              >
                <X size={14} aria-hidden="true" />
              </button>
            </Popover.Popup>
          </PopoverPositioner>
        </Popover.Portal>
      </Popover.Root>
    </>
  );
}
