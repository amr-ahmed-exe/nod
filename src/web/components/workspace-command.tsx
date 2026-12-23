import { useRef } from 'react';
import { ChevronRight, LoaderCircle } from './icons';
import type { WorkspaceCommand } from '../../shared/contracts';
import type { TrustStep } from '../../shared/trust';
import { usePageData } from '../hooks/use-page-data';
import { Dialog, DialogContent, DialogDescription, DialogTitle, Loading, Notice } from './ui';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

type Command = NonNullable<TrustStep['command']>;

function commandStatus(command: Command) {
  if (command.state === 'running') return uiText('common.running_2');
  if (command.state === 'interrupted') return uiText('common.interrupted');
  if (command.state === 'failed') return uiText('common.failed_2');
  return command.exitCode === null
    ? uiText('common.finished_2')
    : uiText('common.exit', { exitCode: command.exitCode });
}

export function WorkspaceCommandLine({ command, onOpen }: { command: Command; onOpen(): void }) {
  return (
    <button
      type="button"
      className="workspace-command-line"
      onClick={onOpen}
      data-state={command.state}
      data-analytics-private
    >
      <code title={command.command}>{command.command}</code>
      <span className="workspace-command-status">
        {command.state === 'running' && (
          <LoaderCircle size={12} className="spin" aria-hidden="true" />
        )}
        {commandStatus(command)}
      </span>
      <ChevronRight size={12} aria-hidden="true" />
    </button>
  );
}

function CommandOutput({ id }: { id: string }) {
  useInterfaceLanguage();
  const data = usePageData<{ command: WorkspaceCommand }>(`/api/trust/commands/${id}`);
  if (data.error) return <Notice>{data.error}</Notice>;
  if (!data.data) return <Loading label={uiText('common.loading_output')} />;
  const { command } = data.data;
  return (
    <>
      <p
        className="workspace-command-result"
        data-state={command.state}
        data-exit={command.exitCode ?? ''}
      >
        {commandStatus(command)}
        {command.helper && <span>{uiText('common.helper')}</span>}
      </p>
      <pre className="workspace-command-code" tabIndex={0} aria-label={uiText('common.command')}>
        <code>{command.command}</code>
      </pre>
      <h3 className="workspace-command-output-title">{uiText('common.saved_output')}</h3>
      {command.output ? (
        <pre className="workspace-command-output" tabIndex={0}>
          {command.output}
        </pre>
      ) : (
        <p className="workspace-command-empty">
          {command.state === 'running'
            ? uiText('chat.output_is_saved_when_the')
            : uiText('chat.no_output_was_recorded')}
        </p>
      )}
    </>
  );
}

export function WorkspaceCommandDialog({ id, onClose }: { id: string; onClose(): void }) {
  useInterfaceLanguage();
  const opener = useRef(document.activeElement);
  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent
        className="workspace-command-dialog"
        data-analytics-private
        finalFocus={() =>
          opener.current instanceof HTMLElement && opener.current.isConnected
            ? opener.current
            : true
        }
      >
        <DialogTitle>{uiText('common.workspace_command')}</DialogTitle>
        <DialogDescription>{uiText('chat.commands_run_in_nods_isolated')}</DialogDescription>
        <CommandOutput id={id} />
      </DialogContent>
    </Dialog>
  );
}
