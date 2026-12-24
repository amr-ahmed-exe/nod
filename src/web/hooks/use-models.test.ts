import { expect, test } from 'vitest';
import type { ModelConnection } from '../../shared/models';
import { usableConnections } from './use-models';

const connection = (id: string, extra: Partial<ModelConnection>) =>
  ({ id, status: 'connected', ...extra }) as ModelConnection;

test('the demo engine and expired sign-ins are never offered as a connected model', () => {
  const offered = usableConnections([
    connection('demo', { demo: true }),
    connection('expired', { status: 'reconnect' }),
    connection('own', {}),
  ]);
  expect(offered.map((item) => item.id)).toEqual(['own']);
});
