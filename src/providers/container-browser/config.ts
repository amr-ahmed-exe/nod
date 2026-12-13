import type { createAgentBrowserComputer } from '../agent-browser/index.ts';

function muslLibc() {
  if (process.platform !== 'linux') return false;
  try {
    const report = process.report?.getReport() as
      { header?: { glibcVersionRuntime?: string } } | undefined;
    return !report?.header?.glibcVersionRuntime;
  } catch {
    return false;
  }
}

export function containerBrowserOptions(
  dataRoot: string,
  architecture: NodeJS.Architecture = process.arch,
  memoryLimitBytes = process.constrainedMemory(),
): Parameters<typeof createAgentBrowserComputer>[0] {
  if (architecture !== 'arm64' && architecture !== 'x64')
    throw new Error('The workspace browser architecture is unsupported.');
  const lowMemory = memoryLimitBytes > 0 && memoryLimitBytes < 2 * 1024 ** 3;
  const libc = muslLibc() ? 'musl-' : '';
  return {
    dataRoot,
    executable: `/app/node_modules/agent-browser/bin/agent-browser-linux-${libc}${architecture}`,
    browserExecutable: '/app/src/providers/container-browser/chromium.sh',
    platform: 'linux',
    headless: false,
    sandbox: false,
    maxLiveSessions: lowMemory ? 2 : 4,
    ...(lowMemory && { evictIdleMs: 15_000 }),
    viewport: { width: 1440, height: 900 },
  };
}
