import { beforeAll, describe, expect, it } from 'vitest';
import { interfaceReady } from './chat-language';
import {
  commandText,
  filterCommands,
  skillMessage,
  slashCommands,
  visibleCommands,
} from './slash-commands';

beforeAll(() => interfaceReady);

const skills = {
  builtInSkills: [
    {
      name: 'Morning brief',
      description: 'Summarize the day.\nMail and calendar.',
      body: '',
      enabled: true,
    },
    { name: 'Inbox sweep', description: 'Archive newsletters.', body: '', enabled: false },
  ],
  addedSkills: [
    {
      name: 'Expense report',
      description: 'Collect receipts into a sheet.',
      body: '',
      source: '',
      added: '',
      inUse: true,
      hash: 'a',
    },
    {
      name: 'Old import',
      description: 'Not turned on.',
      body: '',
      source: '',
      added: '',
      inUse: false,
      hash: 'b',
    },
  ],
  skills: [
    {
      name: 'تقرير الأسبوع',
      description: 'ملخص أسبوعي',
      body: '',
      learned: '',
      updated: '',
      edited: null,
      task: null,
    },
    {
      name: 'Stale one',
      description: 'Needs a look.',
      body: '',
      learned: '',
      updated: '',
      edited: null,
      task: null,
      stale: true,
    },
    {
      name: 'Morning brief',
      description: 'Overlay of a built-in skill.',
      body: '',
      learned: '',
      updated: '',
      edited: null,
      task: null,
      overlayFor: 'Morning brief',
    },
  ],
};

describe('slash commands', () => {
  it('lists /clear, then the owner skills, then the built-ins that are turned on, once each', () => {
    const names = slashCommands(skills).map((command) => command.name);
    expect(names).toEqual(['clear', 'Expense report', 'تقرير الأسبوع', 'Morning brief']);
    expect(slashCommands(null).map((command) => command.name)).toEqual(['clear']);
  });

  it('keeps a skill named clear from replacing the command and shortens a description to one line', () => {
    const list = slashCommands({
      ...skills,
      builtInSkills: [{ name: 'Clear', description: 'x', body: '', enabled: true }],
      addedSkills: [],
      skills: [],
    });
    expect(list).toHaveLength(1);
    expect(list[0].kind).toBe('clear');
    const brief = slashCommands(skills)[3];
    expect(brief.description).toBe('Summarize the day. Mail and calendar.');
  });

  it('filters by name first, then by description, ignoring case', () => {
    const list = slashCommands(skills);
    expect(filterCommands(list, '').map((command) => command.name)).toHaveLength(4);
    expect(filterCommands(list, 'MORN').map((command) => command.name)).toEqual(['Morning brief']);
    expect(filterCommands(list, 'report').map((command) => command.name)).toEqual([
      'Expense report',
    ]);
    expect(filterCommands(list, 'receipts').map((command) => command.name)).toEqual([
      'Expense report',
    ]);
    expect(filterCommands(list, 'تقرير').map((command) => command.name)).toEqual(['تقرير الأسبوع']);
    expect(filterCommands(list, 'zzz')).toEqual([]);
  });

  it('sends /clear as text and a skill as a plain owner message that names the skill', () => {
    const [clear, , arabic, brief] = slashCommands(skills);
    expect(commandText(clear)).toBe('/clear');
    expect(commandText(brief)).toBe('Use my skill “Morning brief” now.');
    expect(commandText(arabic)).toBe(skillMessage('تقرير الأسبوع'));
  });

  it('shows /clear, every owner skill and six built-ins with a count, and keeps the sections in order when searching', () => {
    const builtIn = Array.from({ length: 37 }, (_, index) => ({
      name: `Built-in ${index + 1}`,
      description: index === 30 ? 'Mentions receipts.' : 'Ready made.',
      body: '',
      enabled: true,
    }));
    const list = slashCommands({ ...skills, builtInSkills: builtIn });
    const empty = visibleCommands(list, '');
    expect(empty.shown.map((command) => command.name)).toEqual([
      'clear',
      'Expense report',
      'تقرير الأسبوع',
      ...builtIn.slice(0, 6).map((skill) => skill.name),
    ]);
    expect(empty.shown.map((command) => command.section)).toEqual([
      'Commands',
      'Your skills',
      'Your skills',
      ...Array(6).fill('Built-in skills'),
    ]);
    expect(empty.more).toBe(31);
    const found = visibleCommands(list, 'receipts');
    expect(found.more).toBe(0);
    expect(found.shown.map((command) => command.name)).toEqual(['Expense report', 'Built-in 31']);
    const wide = visibleCommands(list, 'e');
    const sections = wide.shown.map((command) => command.section);
    expect(sections).toEqual(
      [...sections].sort(
        (a, b) =>
          ['Commands', 'Your skills', 'Built-in skills'].indexOf(a) -
          ['Commands', 'Your skills', 'Built-in skills'].indexOf(b),
      ),
    );
    expect(sections[0]).toBe('Commands');
  });
});
