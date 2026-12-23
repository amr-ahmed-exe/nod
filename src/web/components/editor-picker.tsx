import type { Editor } from '@tiptap/core';
import { useEffect, useId, useRef, useState, type ReactNode } from 'react';
import { createPortal } from 'react-dom';

export interface PickerEntry {
  key: string;
  label: string;
  hint?: string;
  section?: string;
  icon: ReactNode;
}

export interface PickerRange {
  from: number;
  to: number;
}

interface Open extends PickerRange {
  query: string;
  index: number;
  left: number;
  bottom: number;
  room: number;
}

export function EditorPicker<T extends PickerEntry>({
  editor,
  label,
  find,
  entries,
  footer,
  onPick,
  onOpen,
}: {
  editor: Editor;
  label: string;
  find(editor: Editor): (PickerRange & { query: string }) | null;
  entries(query: string): T[];
  footer?(query: string): string | undefined;
  onPick(entry: T, range: PickerRange): void;
  onOpen?(): void;
}) {
  const id = useId();
  const listId = `${id}-list`;
  const [menu, setMenu] = useState<Open>();
  const list = useRef<HTMLDivElement>(null);
  const dismissed = useRef<string | null>(null);
  const latest = useRef({ find, onOpen });
  latest.current = { find, onOpen };
  const items = menu ? entries(menu.query) : [];
  const selected = menu ? Math.min(menu.index, Math.max(0, items.length - 1)) : 0;
  const hasItems = items.length > 0;
  const open = Boolean(menu);
  useEffect(() => {
    function update() {
      const found = latest.current.find(editor);
      if (!found || !editor.state.selection.empty) return setMenu(undefined);
      if (dismissed.current === editor.state.doc.textContent) return setMenu(undefined);
      dismissed.current = null;
      const { left } = editor.view.coordsAtPos(found.to);
      const box = (editor.view.dom.closest('form') ?? editor.view.dom).getBoundingClientRect();
      const viewport = window.visualViewport;
      const width = viewport?.width ?? window.innerWidth;
      const start = viewport?.offsetLeft ?? 0;
      setMenu((previous) => ({
        ...found,
        index: previous?.query === found.query ? previous.index : 0,
        left: Math.max(start + 12, Math.min(left, start + width - Math.min(340, width - 24) - 12)),
        bottom: window.innerHeight - box.top + 8,
        room: Math.max(72, box.top - (viewport?.offsetTop ?? 0) - 16),
      }));
    }
    const close = () => setMenu(undefined);
    update();
    editor.on('selectionUpdate', update).on('update', update).on('blur', close);
    const viewport = window.visualViewport;
    window.addEventListener('resize', close);
    viewport?.addEventListener('resize', update);
    viewport?.addEventListener('scroll', update);
    return () => {
      editor.off('selectionUpdate', update).off('update', update).off('blur', close);
      window.removeEventListener('resize', close);
      viewport?.removeEventListener('resize', update);
      viewport?.removeEventListener('scroll', update);
    };
  }, [editor]);
  const shown = open && hasItems;
  const activeId = shown ? `${id}-option-${selected}` : undefined;
  useEffect(() => {
    if (!shown) return;
    const dom = editor.view.dom;
    const before = dom.getAttribute('role');
    dom.setAttribute('role', 'combobox');
    dom.setAttribute('aria-haspopup', 'listbox');
    dom.setAttribute('aria-controls', listId);
    dom.setAttribute('aria-expanded', 'true');
    return () => {
      if (before === null) dom.removeAttribute('role');
      else dom.setAttribute('role', before);
      for (const name of [
        'aria-haspopup',
        'aria-controls',
        'aria-expanded',
        'aria-activedescendant',
      ])
        dom.removeAttribute(name);
    };
  }, [editor, shown, listId]);
  useEffect(() => {
    if (!shown || !activeId) return;
    editor.view.dom.setAttribute('aria-activedescendant', activeId);
  }, [editor, shown, activeId]);
  useEffect(() => {
    if (open) latest.current.onOpen?.();
  }, [open]);
  function pick(entry: T) {
    if (!menu) return;
    dismissed.current = null;
    onPick(entry, { from: menu.from, to: menu.to });
    dismissed.current = editor.state.doc.textContent;
    setMenu(undefined);
  }
  useEffect(() => {
    if (!open || !hasItems) return;
    list.current?.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: 'nearest' });
    function key(event: KeyboardEvent) {
      if (
        event.isComposing ||
        !['Enter', 'Tab', 'ArrowDown', 'ArrowUp', 'Escape'].includes(event.key)
      )
        return;
      event.stopImmediatePropagation();
      event.preventDefault();
      if (event.key === 'Escape') {
        dismissed.current = editor.state.doc.textContent;
        return setMenu(undefined);
      }
      if (event.key === 'Enter' || event.key === 'Tab') return pick(items[selected]);
      setMenu((previous) =>
        previous
          ? {
              ...previous,
              index:
                (selected + (event.key === 'ArrowDown' ? 1 : -1) + items.length) % items.length,
            }
          : previous,
      );
    }
    const dom = editor.view.dom;
    dom.addEventListener('keydown', key, true);
    return () => dom.removeEventListener('keydown', key, true);
  });
  if (!menu || !hasItems) return null;
  return createPortal(
    <div
      ref={list}
      id={listId}
      role="listbox"
      aria-label={label}
      className="menu editor-picker"
      style={{ left: menu.left, bottom: menu.bottom, maxHeight: Math.min(280, menu.room) }}
    >
      {items.map((entry, index) => (
        <div key={entry.key} role="presentation">
          {entry.section && entry.section !== items[index - 1]?.section && (
            <div className="editor-picker-section" role="presentation" dir="auto">
              {entry.section}
            </div>
          )}
          <button
            type="button"
            role="option"
            id={`${id}-option-${index}`}
            className="menu-item"
            aria-selected={selected === index}
            onMouseDown={(event) => event.preventDefault()}
            onClick={() => pick(entry)}
          >
            {entry.icon}
            <span>
              <strong>
                <bdi>{entry.label}</bdi>
              </strong>
              {entry.hint && (
                <small>
                  <bdi>{entry.hint}</bdi>
                </small>
              )}
            </span>
          </button>
        </div>
      ))}
      {menu && footer?.(menu.query) && (
        <div className="editor-picker-section" role="presentation" dir="auto">
          {footer(menu.query)}
        </div>
      )}
    </div>,
    document.body,
  );
}
