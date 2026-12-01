import { join } from 'node:path';
import { prepareRelease } from './release-plan.mjs';

try {
  const manifest = prepareRelease(process.cwd(), process.env);
  console.log('Prepared Nod ' + manifest.version + ' from ' + manifest.source + '.');
  console.log('Manifest: ' + join('desktop', 'release.json'));
  console.log('Notes: ' + join('.local', 'nod-release-notes.md'));
} catch (error) {
  console.error(error.message);
  process.exit(1);
}
