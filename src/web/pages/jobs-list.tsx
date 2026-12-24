import { useEffect, useRef, useState } from 'react';
import { Button, SearchField } from '../components/ui';
import { uiText } from '../lib/chat-language';

export function DeleteButton({
  label = uiText('common.delete'),
  confirm,
  disabled,
  onDelete,
}: {
  label?: string;
  confirm: string;
  disabled: boolean;
  onDelete(): void;
}) {
  const [asking, setAsking] = useState(false);
  return asking ? (
    <>
      <Button
        size="sm"
        variant="destructive"
        disabled={disabled}
        onClick={() => {
          setAsking(false);
          onDelete();
        }}
      >
        {confirm}
      </Button>
      <Button size="sm" variant="ghost" disabled={disabled} onClick={() => setAsking(false)}>
        {uiText('common.keep_2')}
      </Button>
    </>
  ) : (
    <Button size="sm" variant="ghost" disabled={disabled} onClick={() => setAsking(true)}>
      {label}
    </Button>
  );
}

export function useKept<T>(data: T | null, list: string) {
  const kept = useRef({ data, list });
  if (data || kept.current.list !== list) kept.current = { data, list };
  return kept.current.data;
}

export function JobSearch({ label, onSearch }: { label: string; onSearch(search: string): void }) {
  const [text, setText] = useState('');
  const latest = useRef(onSearch);
  latest.current = onSearch;
  useEffect(() => {
    const timer = setTimeout(() => latest.current(text.trim()), text.trim() ? 250 : 0);
    return () => clearTimeout(timer);
  }, [text]);
  return (
    <SearchField
      value={text}
      maxLength={80}
      placeholder={label}
      aria-label={label}
      onChange={(event) => setText(event.target.value)}
      onClear={() => setText('')}
    />
  );
}
