import type { MemoryView } from '../../shared/memory';

export interface SlashCommand {
  name: string;
  description: string;
  kind: 'clear' | 'skill';
}

type Skills = Pick<MemoryView, 'skills' | 'addedSkills' | 'builtInSkills'>;

const clear: SlashCommand = {
  name: 'clear',
  description: 'Start a fresh chat. Tasks, files, accounts and memory stay.',
  kind: 'clear',
};

function oneLine(value: string) {
  const line = value.replace(/\s+/g, ' ').trim();
  return line.length > 140 ? `${line.slice(0, 139).trimEnd()}…` : line;
}

export function slashCommands(skills?: Skills | null): SlashCommand[] {
  const commands = [clear];
  if (!skills) return commands;
  const seen = new Set([clear.name]);
  const add = (name: string, description: string) => {
    const key = name.trim().toLowerCase();
    if (!key || seen.has(key)) return;
    seen.add(key);
    commands.push({
      name: name.trim(),
      description: oneLine(description) || 'Run this skill.',
      kind: 'skill',
    });
  };
  for (const skill of skills.builtInSkills) if (skill.enabled) add(skill.name, skill.description);
  for (const skill of skills.addedSkills) if (skill.inUse) add(skill.name, skill.description);
  for (const skill of skills.skills)
    if (!skill.stale && !skill.overlayFor) add(skill.name, skill.description);
  return commands;
}

export function filterCommands(commands: SlashCommand[], query: string): SlashCommand[] {
  const needle = query.trim().toLowerCase();
  if (!needle) return commands;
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
    .sort((a, b) => a.rank - b.rank || a.index - b.index)
    .map((item) => item.command);
}

export function skillMessage(name: string) {
  return `Use my skill “${name}” now.`;
}

export function commandText(command: SlashCommand) {
  return command.kind === 'clear' ? '/clear' : skillMessage(command.name);
}
