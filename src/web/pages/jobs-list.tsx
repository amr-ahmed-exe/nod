import { useState } from 'react';
import { Button } from '../components/ui';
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
