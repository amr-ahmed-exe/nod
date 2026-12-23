import type { Editor } from '@tiptap/core';
import { useEffect, useState } from 'react';
import type { MemoryView } from '../../shared/memory';
import { usePageData } from '../hooks/use-page-data';
import {
  commandText,
  slashCommands,
  visibleCommands,
  type SlashCommand,
} from '../lib/slash-commands';
import { RotateCcw, Sparkles } from './icons';
import { EditorPicker, type PickerEntry } from './editor-picker';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

type SlashEntry = PickerEntry & { command: SlashCommand };

type Skills = Pick<MemoryView, 'skills' | 'addedSkills' | 'builtInSkills'>;

const sectionName = (section: string) =>
  section === 'Commands'
    ? uiText('slash.commands')
    : section === 'Your skills'
      ? uiText('slash.your_skills')
      : uiText('slash.built_in_skills');

function SkillSource({ onLoad }: { onLoad(skills: Skills): void }) {
  const { data } = usePageData<MemoryView>('/api/memory');
  useEffect(() => {
    if (data) onLoad(data);
  }, [data, onLoad]);
  return null;
}

export function SlashPicker({
  editor,
  skills: withSkills,
  onRun,
}: {
  editor: Editor;
  skills: boolean;
  onRun(text: string, send: boolean): void;
}) {
  useInterfaceLanguage();
  const [wanted, setWanted] = useState(false);
  const [skills, setSkills] = useState<Skills | null>(null);
  const commands = slashCommands(withSkills ? skills : null);
  return (
    <>
      {withSkills && wanted && <SkillSource onLoad={setSkills} />}
      <EditorPicker
        editor={editor}
        label={uiText('common.commands')}
        onOpen={() => setWanted(true)}
        find={(current) => {
          const { doc } = current.state;
          const match = /^\/([^/\n]{0,40})$/u.exec(doc.textContent);
          if (!match || doc.childCount !== 1 || doc.firstChild?.type.name !== 'paragraph')
            return null;
          return { query: match[1], from: 1, to: 1 + doc.textContent.length };
        }}
        entries={(query): SlashEntry[] =>
          visibleCommands(commands, query).shown.map((command) => ({
            key: command.name,
            section: sectionName(command.section),
            label: `/${command.name}`,
            hint: command.description,
            icon:
              command.kind === 'clear' ? (
                <RotateCcw size={18} aria-hidden="true" />
              ) : (
                <Sparkles size={18} aria-hidden="true" />
              ),
            command,
          }))
        }
        footer={(query) => {
          const { more } = visibleCommands(commands, query);
          return more > 0 ? uiText('chat.type_to_search_more', { more }) : undefined;
        }}
        onPick={(entry) => onRun(commandText(entry.command), entry.command.kind === 'skill')}
      />
    </>
  );
}
