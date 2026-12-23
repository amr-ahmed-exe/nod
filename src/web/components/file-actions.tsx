import { createContext, useContext, useEffect, useRef, useState } from 'react';
import { Popover } from '@base-ui/react/popover';
import { Copy, Download, List, Plus } from './icons';
import type { Artifact } from '../../shared/contracts';
import type { Bot } from '../lib/bots';
import type { ImagePreview } from './attachment-images';
import { artifactFromPreview, reuseFile } from './attachment-files';
import { ownedArtifactUrl } from '../lib/attachment-url';
import { copyImage, selectedText } from '../lib/clipboard';
import { desktopFileAction, desktopFilesAvailable } from '../lib/desktop';
import { errorMessage } from '../lib/api';
import { Button, PopoverPositioner, PopoverRoot } from './ui';
import { analyticsForCurrentSession } from '../lib/analytics';
import { attachmentKind, textPreviewBytes } from '../lib/attachment-kind';
import { ActionMenu, ActionMenuItem, actionMenuTabTarget } from './action-menu';
import { exportFile, exportFormats, tabSeparated } from '../lib/convert';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

export const AttachTargets = createContext<{
  bots: Bot[];
  onAttach(artifact: Artifact, botId?: string): void;
} | null>(null);

export function fileDrag(event: React.DragEvent, item: ImagePreview) {
  const artifact = artifactFromPreview(item);
  if (!ownedArtifactUrl(artifact.url)) return;
  event.dataTransfer.setData('application/x-nod-artifact', JSON.stringify(artifact));
  event.dataTransfer.setData('text/uri-list', new URL(artifact.url, location.origin).href);
  event.dataTransfer.effectAllowed = 'copy';
}

const savedMessage = (name: string) => uiText('shell.saved_to_downloads', { name });

export function FileActions({
  item,
  location = 'message',
}: {
  item: ImagePreview;
  location?: 'message' | 'drawer';
}) {
  useInterfaceLanguage();
  const attachTargets = useContext(AttachTargets);
  const artifact = artifactFromPreview(item);
  const kind = attachmentKind(item.mimeType ?? '', item.name) ?? 'file';
  const actions = useRef<HTMLSpanElement>(null);
  const noticePanel = useRef<HTMLDivElement>(null);
  const noticeTabTarget = useRef<HTMLElement | null>(null);
  const focusNotice = useRef(false);
  const focusOrigin = useRef<HTMLElement | null>(null);
  const returnFocus = useRef(true);
  const activeId = useRef(item.id);
  activeId.current = item.id;
  const [notice, setNotice] = useState('');
  const [savedName, setSavedName] = useState('');
  const [menuOpen, setMenuOpen] = useState(false);
  const [busy, setBusy] = useState(false);
  const followUp = savedName !== '' && notice === savedMessage(savedName);
  useEffect(() => {
    setNotice('');
    setSavedName('');
    setMenuOpen(false);
    setBusy(false);
    focusNotice.current = false;
    focusOrigin.current = null;
  }, [item.id]);
  useEffect(() => {
    if (!busy || !focusNotice.current) return;
    const cancel = () => {
      focusNotice.current = false;
    };
    const moved = (event: FocusEvent) => {
      if (event.target !== focusOrigin.current) cancel();
    };
    document.addEventListener('focusin', moved, true);
    document.addEventListener('pointerdown', cancel, true);
    document.addEventListener('keydown', cancel, true);
    return () => {
      document.removeEventListener('focusin', moved, true);
      document.removeEventListener('pointerdown', cancel, true);
      document.removeEventListener('keydown', cancel, true);
    };
  }, [busy]);
  const image = /^image\/(png|jpeg|webp|gif|avif|bmp)$/.test(item.mimeType ?? '');
  useEffect(() => {
    const target =
      actions.current?.closest<HTMLElement>(
        '.attachment-card,.attachment-image-item,.artifact-drawer-panel',
      ) ?? actions.current;
    if (!target || !desktopFilesAvailable()) return;
    const open = (event: MouseEvent) => {
      if (
        selectedText(target) ||
        (event.target as Element).closest('a[href],input,textarea,select,[contenteditable]')
      )
        return;
      event.preventDefault();
      event.stopPropagation();
      setMenuOpen(true);
    };
    target.addEventListener('contextmenu', open);
    return () => target.removeEventListener('contextmenu', open);
  }, [item.id, item.url, item.downloadUrl, image]);
  useEffect(() => {
    if (!notice || followUp) return;
    const timer = setTimeout(() => setNotice(''), 5000);
    return () => clearTimeout(timer);
  }, [notice, followUp]);
  useEffect(() => {
    if (!notice) return;
    const leave = (event: FocusEvent) => {
      if (noticePanel.current?.contains(event.target as Node)) return;
      returnFocus.current = false;
      noticeTabTarget.current = null;
      setNotice('');
    };
    const escape = (event: KeyboardEvent) => {
      if (event.key === 'Escape' && !event.isComposing) event.preventDefault();
    };
    document.addEventListener('focusin', leave);
    document.addEventListener('keydown', escape, true);
    return () => {
      document.removeEventListener('focusin', leave);
      document.removeEventListener('keydown', escape, true);
    };
  }, [notice]);
  const converted =
    location === 'drawer' && kind !== 'file' && (kind === 'html' || item.size <= textPreviewBytes)
      ? exportFormats[kind]
      : undefined;
  const original =
    kind === 'html'
      ? uiText('common.html_file')
      : kind === 'markdown'
        ? uiText('common.markdown_file')
        : kind === 'spreadsheet'
          ? uiText('common.file', {
              Excel:
                /\.ods$/i.test(item.name) || artifact.mimeType.includes('opendocument')
                  ? 'OpenDocument'
                  : 'Excel',
            })
          : uiText('common.file_2', {
              CSV: tabSeparated(item.name, artifact.mimeType) ? 'TSV' : 'CSV',
            });
  if (!ownedArtifactUrl(artifact.url)) return null;
  function attach(botId?: string, capture = analyticsForCurrentSession()) {
    if (attachTargets) {
      capture('artifact_action', {
        kind,
        location,
        action: 'reuse_requested',
      });
      attachTargets.onAttach(artifact, botId);
      return;
    }
    reuseFile(item, location, capture);
  }
  async function run(action: string, origin?: HTMLElement, capture = analyticsForCurrentSession()) {
    if (action === 'reuse') {
      attach(undefined, capture);
      return;
    }
    focusOrigin.current = origin ?? null;
    focusNotice.current = action === 'save' && origin === document.activeElement;
    const id = item.id;
    if (activeId.current === id) setBusy(true);
    try {
      if (action === 'export' && converted && kind !== 'file') {
        const note = await exportFile(
          artifact.url,
          item.name,
          artifact.mimeType,
          item.size,
          kind,
          converted.format,
        );
        if (note && activeId.current === id) setNotice(note);
        capture('artifact_action', {
          kind,
          location,
          action: converted.format === 'pdf' ? 'print' : 'download_requested',
        });
      } else if (action === 'copy') {
        await copyImage(artifact.url);
        capture('artifact_action', { kind, location, action: 'copy' });
        if (activeId.current === id) setNotice(uiText('common.image_copied'));
      } else {
        const done = await desktopFileAction(artifact.id, action as 'save' | 'open' | 'show');
        capture('artifact_action', {
          kind,
          location,
          action: action === 'save' ? 'download' : action === 'open' ? 'open' : 'reveal',
        });
        if (activeId.current === id) {
          if (done.saved) {
            setSavedName(done.name);
            setNotice(savedMessage(done.name));
          } else setNotice(done.note ?? '');
        }
      }
    } catch (cause) {
      if (activeId.current === id) setNotice(errorMessage(cause));
    } finally {
      if (activeId.current === id) setBusy(false);
    }
  }
  return (
    <PopoverRoot
      open={Boolean(notice)}
      onOpenChange={(open, details) => {
        if (open) return;
        if (['outside-press', 'focus-out'].includes(details.reason)) {
          returnFocus.current = false;
          noticeTabTarget.current = null;
        }
        setNotice('');
      }}
    >
      <span className="file-actions" ref={actions}>
        {attachTargets && attachTargets.bots.length > 0 ? (
          <ActionMenu
            label={uiText('files.use_in_message', { name: item.name })}
            trigger={
              <Button variant="ghost" size="icon" title={uiText('files.add_to_message')}>
                <Plus size={15} />
              </Button>
            }
          >
            {(close) => (
              <>
                <ActionMenuItem
                  onClick={() => {
                    close();
                    attach();
                  }}
                >
                  Nod
                </ActionMenuItem>
                {attachTargets.bots.map((bot) => (
                  <ActionMenuItem
                    key={bot.id}
                    onClick={() => {
                      close();
                      attach(bot.id);
                    }}
                  >
                    {bot.name}
                  </ActionMenuItem>
                ))}
              </>
            )}
          </ActionMenu>
        ) : (
          <Button
            variant="ghost"
            size="icon"
            aria-label={uiText('files.use_in_message', { name: item.name })}
            title={uiText('files.add_to_message')}
            onClick={() => attach()}
          >
            <Plus size={15} />
          </Button>
        )}
        {image && (
          <Button
            variant="ghost"
            size="icon"
            disabled={busy}
            aria-label={uiText('files.copy_image', { name: item.name })}
            title={uiText('common.copy_image')}
            onClick={() => void run('copy')}
          >
            <Copy size={15} />
          </Button>
        )}
        {converted ? (
          <ActionMenu
            label={uiText('common.download_2', { name: item.name })}
            disabled={busy}
            trigger={
              <Button variant="ghost" size="icon" title={uiText('common.download')}>
                <Download size={15} />
              </Button>
            }
          >
            {(close) => (
              <>
                <ActionMenuItem
                  onClick={() => {
                    close();
                    if (desktopFilesAvailable()) void run('save');
                    else {
                      const link = document.createElement('a');
                      link.href = artifact.url;
                      link.download = item.name;
                      link.click();
                      analyticsForCurrentSession()('artifact_action', {
                        kind,
                        location,
                        action: 'download_requested',
                      });
                    }
                  }}
                >
                  {original}
                </ActionMenuItem>
                <ActionMenuItem
                  onClick={() => {
                    close();
                    void run('export');
                  }}
                >
                  {converted.label}
                </ActionMenuItem>
              </>
            )}
          </ActionMenu>
        ) : desktopFilesAvailable() ? (
          <Button
            variant="ghost"
            size="icon"
            disabled={busy}
            aria-label={uiText('common.save', { name: item.name })}
            title={uiText('files.save_to_downloads')}
            onClick={(event) =>
              void run('save', event.detail === 0 ? event.currentTarget : undefined)
            }
          >
            <Download size={15} />
          </Button>
        ) : (
          <Button
            variant="ghost"
            size="icon"
            title={uiText('common.download_file')}
            render={
              <a
                href={artifact.url}
                download={item.name}
                aria-label={uiText('common.download_2', { name: item.name })}
              />
            }
          >
            <Download size={15} />
          </Button>
        )}
        {desktopFilesAvailable() && (
          <ActionMenu
            label={uiText('files.file_actions_for', { name: item.name })}
            open={menuOpen}
            onOpenChange={setMenuOpen}
            disabled={busy}
            trigger={
              <Button variant="ghost" size="icon" title={uiText('files.more_file_actions')}>
                <List size={15} />
              </Button>
            }
          >
            {(close) => (
              <>
                <ActionMenuItem
                  onClick={() => {
                    close();
                    void run('open');
                  }}
                >
                  {uiText('common.open')}
                </ActionMenuItem>
                <ActionMenuItem
                  onClick={() => {
                    close();
                    void run('save');
                  }}
                >
                  {uiText('files.save_to_downloads')}
                </ActionMenuItem>
                <ActionMenuItem
                  onClick={() => {
                    close();
                    void run('show');
                  }}
                >
                  {uiText('shell.show_in_folder')}
                </ActionMenuItem>
                {image && (
                  <ActionMenuItem
                    onClick={() => {
                      close();
                      void run('copy');
                    }}
                  >
                    {uiText('common.copy_image')}
                  </ActionMenuItem>
                )}
              </>
            )}
          </ActionMenu>
        )}
      </span>
      <Popover.Portal>
        <PopoverPositioner
          className="file-action-notice-positioner"
          anchor={actions}
          side="bottom"
          align="end"
          sideOffset={4}
          collisionPadding={12}
        >
          <Popover.Popup
            ref={noticePanel}
            role="status"
            className={
              followUp ? 'file-action-notice file-action-notice-saved' : 'file-action-notice'
            }
            data-analytics-private
            initialFocus={() => {
              noticeTabTarget.current = null;
              returnFocus.current = true;
              const origin = focusOrigin.current;
              const focus =
                focusNotice.current &&
                (document.activeElement === origin ||
                  (document.activeElement === document.body && origin && !origin.isConnected));
              focusNotice.current = false;
              focusOrigin.current = null;
              return focus
                ? (noticePanel.current?.querySelector<HTMLElement>('button') ?? noticePanel.current)
                : false;
            }}
            onKeyDownCapture={(event) => {
              if (
                event.key !== 'Tab' ||
                event.altKey ||
                event.ctrlKey ||
                event.metaKey ||
                event.nativeEvent.isComposing
              )
                return;
              const items = Array.from(
                noticePanel.current?.querySelectorAll<HTMLElement>('button:not(:disabled),a') ?? [],
              );
              if (document.activeElement !== (event.shiftKey ? items[0] : items.at(-1))) return;
              event.preventDefault();
              event.stopPropagation();
              const controls = Array.from(
                actions.current?.querySelectorAll<HTMLElement>('button:not(:disabled),a') ?? [],
              );
              noticeTabTarget.current = actionMenuTabTarget(
                event.shiftKey ? controls[0] : controls.at(-1),
                event.shiftKey,
                noticePanel.current,
              );
              setNotice('');
            }}
            finalFocus={() => {
              if (!returnFocus.current) return false;
              const target = noticeTabTarget.current;
              if (target?.isConnected) return target;
              const focused = document.activeElement;
              if (focused !== document.body && !focused?.closest('.file-action-notice'))
                return false;
              return (
                actions.current?.querySelector<HTMLElement>('button:not(:disabled),a') ?? false
              );
            }}
          >
            <span title={notice}>{notice}</span>
            {followUp && (
              <>
                <Button type="button" variant="ghost" size="sm" onClick={() => void run('open')}>
                  {uiText('common.open')}
                </Button>
                <Button type="button" variant="ghost" size="sm" onClick={() => void run('show')}>
                  {uiText('shell.show_in_folder')}
                </Button>
              </>
            )}
          </Popover.Popup>
        </PopoverPositioner>
      </Popover.Portal>
    </PopoverRoot>
  );
}
