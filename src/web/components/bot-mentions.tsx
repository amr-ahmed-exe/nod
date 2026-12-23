import type { Editor } from '@tiptap/core';
import { useContext, useEffect, useState } from 'react';
import type { ArtifactEntry } from '../../shared/contracts';
import { usePageData } from '../hooks/use-page-data';
import { ownedArtifactUrl } from '../lib/attachment-url';
import { ChatBots, type Bot } from '../lib/bots';
import { reuseFile } from './attachment-files';
import { FileGlyph } from './attachment-glyph';
import type { ImagePreview } from './attachment-images';
import { BotAvatar } from './bot-avatar';
import { EditorPicker, type PickerEntry } from './editor-picker';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

const typeLabels: Record<string, string> = {
  get docs() {
    return uiText('common.docs');
  },
  get slides() {
    return uiText('common.slides');
  },
  get data() {
    return uiText('common.data');
  },
  get images() {
    return uiText('common.images');
  },
  get files() {
    return uiText('common.files');
  },
};
const shownFiles = 8;

type MentionEntry = PickerEntry &
  ({ bot: Bot; file?: undefined } | { file: RecentFile; bot?: undefined });

type RecentFile = ImagePreview & { hint?: string };

function RecentFiles({ onLoad }: { onLoad(files: RecentFile[]): void }) {
  const { data } = usePageData<{ artifacts: ArtifactEntry[] }>('/api/artifacts?limit=20');
  const artifacts = data?.artifacts;
  useEffect(() => {
    if (!artifacts) return;
    onLoad(
      artifacts.map((entry) => ({
        id: entry.artifact.id,
        url: entry.artifact.url,
        name: entry.artifact.name,
        size: entry.artifact.size,
        mimeType: entry.artifact.mimeType,
        version: entry.artifact.version,
        ...(entry.type ? { hint: typeLabels[entry.type] } : {}),
      })),
    );
  }, [artifacts, onLoad]);
  return null;
}

export function MentionPicker({
  editor,
  files: chatFiles = [],
  bots: allowBots = true,
}: {
  editor: Editor;
  files?: ImagePreview[];
  bots?: boolean;
}) {
  useInterfaceLanguage();
  const bots = useContext(ChatBots);
  const [wanted, setWanted] = useState(false);
  const [recent, setRecent] = useState<RecentFile[]>([]);
  const files: RecentFile[] = [
    ...chatFiles.filter((item) => ownedArtifactUrl(item.url)).reverse(),
    ...recent,
  ].filter((item, index, all) => all.findIndex((other) => other.id === item.id) === index);
  function entries(query: string): MentionEntry[] {
    const needle = query.toLowerCase();
    const matchedBots = allowBots
      ? bots
          .filter((bot) => `${bot.name} ${bot.job}`.toLowerCase().includes(needle))
          .map((bot): MentionEntry => ({
            key: `bot:${bot.id}`,
            label: bot.name,
            hint: bot.job,
            section: uiText('common.bots'),
            icon: <BotAvatar avatar={bot.avatar} name={bot.name} size="sm" paused />,
            bot,
          }))
      : [];
    const matchedFiles = files
      .filter((item) => item.name.toLowerCase().includes(needle))
      .slice(0, shownFiles)
      .map((file): MentionEntry => ({
        key: `file:${file.id}`,
        label: file.name,
        hint: file.hint,
        section: uiText('common.files'),
        icon: <FileGlyph name={file.name} mimeType={file.mimeType ?? ''} size={20} />,
        file,
      }));
    return [...matchedBots, ...matchedFiles];
  }
  return (
    <>
      {wanted && <RecentFiles onLoad={setRecent} />}
      <EditorPicker
        editor={editor}
        label={allowBots ? uiText('chat.mention_a_bot_or_attach') : uiText('chat.attach_a_file')}
        onOpen={() => setWanted(true)}
        find={(current) => {
          const { selection } = current.state;
          const { $from } = selection;
          const before = $from.parent.textBetween(
            Math.max(0, $from.parentOffset - 64),
            $from.parentOffset,
            '\n',
            '\ufffc',
          );
          const match = /(?:^|\s|\()@([^@\n]{0,40})$/u.exec(before);
          if (!match || current.isActive('codeBlock') || current.isActive('code')) return null;
          return {
            query: match[1],
            from: $from.pos - match[1].length - 1,
            to: $from.pos,
          };
        }}
        entries={entries}
        onPick={(entry, range) => {
          if (entry.bot)
            editor
              .chain()
              .focus()
              .insertContentAt(range, [
                { type: 'botMention', attrs: { name: entry.bot.name, botId: entry.bot.id } },
                { type: 'text', text: ' ' },
              ])
              .run();
          else {
            editor.chain().focus().deleteRange(range).run();
            reuseFile(entry.file, 'composer');
          }
        }}
      />
    </>
  );
}
