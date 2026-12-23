import type { MemoryView } from '../../shared/memory';
import { uiText } from './chat-language';

export type SlashSection = 'Commands' | 'Your skills' | 'Built-in skills';

export interface SlashCommand {
  name: string;
  description: string;
  kind: 'clear' | 'skill';
  section: SlashSection;
}

export const SECTIONS: SlashSection[] = ['Commands', 'Your skills', 'Built-in skills'];
export const FIRST_BUILT_IN = 6;

type Skills = Pick<MemoryView, 'skills' | 'addedSkills' | 'builtInSkills'>;

const clear: SlashCommand = {
  name: 'clear',
  get description() {
    return uiText('slash.clear');
  },
  kind: 'clear',
  section: 'Commands',
};

function oneLine(value: string) {
  const line = value.replace(/\s+/g, ' ').trim();
  return line.length > 140 ? `${line.slice(0, 139).trimEnd()}…` : line;
}

export function slashCommands(skills?: Skills | null): SlashCommand[] {
  const commands = [clear];
  if (!skills) return commands;
  const seen = new Set([clear.name]);
  const add = (name: string, description: string, section: SlashSection) => {
    const key = name.trim().toLowerCase();
    if (!key || seen.has(key)) return;
    seen.add(key);
    commands.push({
      name: name.trim(),
      description: oneLine(description) || uiText('slash.run_this_skill'),
      kind: 'skill',
      section,
    });
  };
  for (const skill of skills.addedSkills)
    if (skill.inUse) add(skill.name, skill.description, 'Your skills');
  for (const skill of skills.skills)
    if (!skill.stale && !skill.overlayFor) add(skill.name, skill.description, 'Your skills');
  for (const skill of skills.builtInSkills)
    if (skill.enabled) add(skill.name, skill.description, 'Built-in skills');
  return commands;
}

export function filterCommands(commands: SlashCommand[], query: string): SlashCommand[] {
  const needle = query.trim().toLowerCase();
  if (!needle) return commands;
  const order = (command: SlashCommand) => SECTIONS.indexOf(command.section);
  const rank = (command: SlashCommand) => {
    const name = command.name.toLowerCase();
    if (name.startsWith(needle)) return 0;
    if (name.includes(needle)) return 1;
    if (command.description.toLowerCase().includes(needle)) return 2;
    return 3;
  };
  return commands
    .map((command, index) => ({ command, index, rank: rank(command) }))
    .filter((item) => item.rank < 3)
    .sort((a, b) => order(a.command) - order(b.command) || a.rank - b.rank || a.index - b.index)
    .map((item) => item.command);
}

export function visibleCommands(
  commands: SlashCommand[],
  query: string,
): { shown: SlashCommand[]; more: number } {
  if (query.trim()) return { shown: filterCommands(commands, query), more: 0 };
  let builtIn = 0;
  const shown = commands.filter(
    (command) => command.section !== 'Built-in skills' || ++builtIn <= FIRST_BUILT_IN,
  );
  return { shown, more: commands.length - shown.length };
}

export function skillMessage(name: string) {
  return uiText('slash.use_my_skill', { name });
}

export function commandText(command: SlashCommand) {
  return command.kind === 'clear' ? '/clear' : skillMessage(command.name);
}
