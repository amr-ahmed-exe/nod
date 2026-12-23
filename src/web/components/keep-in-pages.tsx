import { useState } from 'react';
import type { PageView } from '../../shared/pages';
import { errorMessage, post } from '../lib/api';
import { ownedArtifactUrl } from '../lib/attachment-url';
import { navigate } from '../lib/navigation';
import type { ImagePreview } from './attachment-images';
import { artifactFromPreview } from './attachment-files';
import { LayoutDashboard } from './icons';
import { Button } from './ui';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

export function KeepInPages({ item }: { item: ImagePreview }) {
  useInterfaceLanguage();
  const [busy, setBusy] = useState(false);
  const [page, setPage] = useState<PageView | null>(null);
  const artifact = artifactFromPreview(item);
  if (!ownedArtifactUrl(artifact.url)) return null;
  if (page)
    return (
      <Button variant="ghost" size="sm" onClick={() => navigate(`/pages?page=${page.id}`)}>
        {uiText('chat.open_in_pages')}
      </Button>
    );
  return (
    <Button
      variant="ghost"
      size="icon"
      disabled={busy}
      aria-label={uiText('chat.keep_in_pages', { name: item.name })}
      title={uiText('chat.keep_in_pages_2')}
      onClick={async () => {
        setBusy(true);
        try {
          setPage(await post<PageView>('/api/pages', { artifactId: artifact.id }));
        } catch (cause) {
          window.dispatchEvent(
            new CustomEvent('nod:file-notice', {
              detail: `Nod couldn't keep ${item.name} in Pages: ${errorMessage(cause)}`,
            }),
          );
        } finally {
          setBusy(false);
        }
      }}
    >
      <LayoutDashboard size={16} />
    </Button>
  );
}
