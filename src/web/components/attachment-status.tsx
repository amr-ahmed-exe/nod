import { Download } from './common-icons';
import { ownedArtifactUrl } from '../lib/attachment-url';
import type { ImagePreview } from './attachment-images';
import { FileGlyph } from './attachment-glyph';
import { Button, Skeleton } from './ui';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

export function PreviewUnavailable({
  item,
  message = uiText('common.preview_unavailable'),
}: {
  item: ImagePreview;
  message?: string;
}) {
  useInterfaceLanguage();
  return (
    <div className="artifact-empty" role="status">
      <FileGlyph name={item.name} mimeType={item.mimeType ?? ''} size={32} />
      <span>{message}</span>
      {item.downloadUrl && ownedArtifactUrl(item.downloadUrl) && (
        <Button
          variant="outline"
          size="sm"
          render={<a href={item.downloadUrl} download={item.name} />}
        >
          <Download size={16} aria-hidden="true" />
          {uiText('common.download')}
        </Button>
      )}
    </div>
  );
}

export function PreviewLoading() {
  useInterfaceLanguage();
  return (
    <div className="artifact-loading" role="status" aria-label={uiText('common.loading_preview')}>
      {[72, 88, 64, 80, 46].map((width) => (
        <Skeleton key={width} style={{ width: `${width}%` }} />
      ))}
    </div>
  );
}
