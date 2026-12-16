import { expect, test } from 'vitest';
import { parseMemoryImport } from './memory-import';

test('a memory import keeps indented sub-bullets and drops prose around bullets', () => {
  const notes = parseMemoryImport(
    [
      '## People',
      'Here is what I know:',
      '- Partner: Anna',
      '  - Birthday March 3',
      '\t* Allergic to nuts',
      '    1. Carries an inhaler',
    ].join('\n'),
  );
  expect(notes).toEqual([
    { area: 'people', text: 'Partner: Anna' },
    { area: 'people', text: 'Birthday March 3' },
    { area: 'people', text: 'Allergic to nuts' },
    { area: 'people', text: 'Carries an inhaler' },
  ]);
});
