import { spawn } from 'node:child_process';
import { basename } from 'node:path';

export function run(command, args, { output = 'combined', timeout = 120_000, ...options } = {}) {
  return new Promise((accept, reject) => {
    const child = spawn(command, args, { stdio: ['ignore', 'pipe', 'pipe'], ...options });
    let stdout = '';
    let stderr = '';
    let expired = false;
    let killTimer;
    const timer = setTimeout(() => {
      expired = true;
      child.kill('SIGTERM');
      killTimer = setTimeout(() => {
        child.kill('SIGKILL');
        child.stdout?.destroy();
        child.stderr?.destroy();
      }, 5_000);
    }, timeout);
    child.stdout?.on('data', (value) => {
      stdout = (stdout + value).slice(-8 * 1024 * 1024);
    });
    child.stderr?.on('data', (value) => {
      stderr = (stderr + value).slice(-8 * 1024 * 1024);
    });
    child.once('error', () => reject(new Error(`${basename(command)} could not start.`)));
    child.once('close', (code) => {
      clearTimeout(timer);
      clearTimeout(killTimer);
      if (expired || code !== 0)
        reject(
          Object.assign(
            new Error(`${basename(command)} failed${expired ? ' (timed out)' : ` (${code})`}.`),
            { diagnostic: (stdout + stderr).slice(-4096) },
          ),
        );
      else accept((output === 'stdout' ? stdout : stdout + stderr).trim());
    });
  });
}
