import { describe, expect, it } from 'vitest';
import { ApiError } from './api';
import { refusal, refusalText } from './refusal';

describe('a refusal in the interface language', () => {
  it('translates the code and keeps the cause from Windows or the database', () => {
    const shown = refusalText({
      code: 'backup_files',
      message: 'Your current data is unchanged. Could not write the backup: Access is denied.',
      values: { unchanged: 'yes', cause: 'Access is denied.' },
    });
    expect(shown).not.toContain('Could not write the backup');
    expect(shown).toContain('\u2068Access is denied.\u2069');
  });

  it('keeps the server reason when it has no code', () => {
    expect(refusal(new ApiError('db error: the disk is full', 500))).toBe(
      'db error: the disk is full',
    );
  });
});
