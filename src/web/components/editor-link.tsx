import { useEffect, useId, useRef, useState } from 'react';
import type { Editor } from '@tiptap/core';
import { safeMessageLink } from '../lib/message-links';
import { Check, Link2, Unlink, X } from './common-icons';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

function linkHref(value: string) {
  const text = value.trim();
  if (!text) return null;
  return (
    safeMessageLink(
      text.startsWith('/') || /^[a-z][a-z\d+.-]*:/i.test(text) ? text : `https://${text}`,
      window.location.origin,
    )?.href ?? null
  );
}

export function EditorLink({ editor, closePanel }: { editor: Editor; closePanel(): void }) {
  useInterfaceLanguage();
  const id = useId();
  const [url, setUrl] = useState<string>(() => editor.getAttributes('link').href ?? '');
  const [linkError, setLinkError] = useState(false);
  const urlInput = useRef<HTMLInputElement>(null);
  useEffect(() => {
    urlInput.current?.focus();
  }, []);
  function applyLink() {
    const href = linkHref(url);
    if (!href) return setLinkError(true);
    editor.chain().focus().extendMarkRange('link').unsetMark('rawPaste').setLink({ href }).run();
    closePanel();
  }
  return (
    <div className="editor-link-panel">
      <Link2 size={16} />
      <input
        ref={urlInput}
        onKeyDown={(event) => {
          if (
            event.key !== 'Enter' ||
            event.altKey ||
            event.ctrlKey ||
            event.metaKey ||
            event.nativeEvent.isComposing ||
            event.nativeEvent.keyCode === 229
          )
            return;
          event.preventDefault();
          event.stopPropagation();
          applyLink();
        }}
        type="text"
        aria-label={uiText('common.link_url')}
        placeholder={uiText('chat.type_or_paste_a_link')}
        value={url}
        onChange={(event) => {
          setUrl(event.target.value);
          setLinkError(false);
        }}
        aria-invalid={linkError}
        aria-describedby={linkError ? `${id}-link-error` : undefined}
      />
      {editor.isActive('link') && (
        <button
          type="button"
          className="editor-format-tool"
          aria-label={uiText('common.remove_link')}
          onClick={() => {
            editor.chain().focus().extendMarkRange('link').unsetLink().run();
            closePanel();
          }}
        >
          <Unlink size={16} />
        </button>
      )}
      <button
        type="button"
        className="editor-apply-link"
        aria-label={uiText('common.apply_link')}
        disabled={!url.trim()}
        onClick={applyLink}
      >
        <Check size={16} />
      </button>
      <button
        type="button"
        className="editor-format-tool"
        aria-label={uiText('common.cancel_link')}
        onClick={closePanel}
      >
        <X size={15} />
      </button>
      {linkError && (
        <div id={`${id}-link-error`} className="editor-link-error" role="alert">
          {uiText('chat.enter_a_valid_website_link')}
        </div>
      )}
    </div>
  );
}
