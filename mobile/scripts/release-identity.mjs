import { readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const version = process.env.NOD_DESKTOP_VERSION;
if (!/^\d+\.\d+\.\d+$/.test(version ?? ''))
  throw new Error('Set NOD_DESKTOP_VERSION to the version being released.');
const file = join(fileURLToPath(new URL('..', import.meta.url)), 'src-tauri', 'tauri.conf.json');
const config = JSON.parse(readFileSync(file, 'utf8'));
config.productName = 'Nod';
config.identifier = 'io.github.amrahmedexe.nod';
config.version = version;
writeFileSync(file, `${JSON.stringify(config, null, 2)}\n`);
