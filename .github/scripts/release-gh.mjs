import { existsSync, mkdirSync, readFileSync, rmSync, statSync } from 'node:fs';
import { basename, join } from 'node:path';
import { fail, listFiles, run, runStatus, sha256File } from './release-lib.mjs';

export function gh(args) {
  return run('gh', args);
}

export function ghStatus(args) {
  return runStatus('gh', args);
}

export function ghJson(args) {
  const result = ghStatus(args);
  if (result.status !== 0) {
    fail('gh ' + args.join(' ') + ' failed: ' + (result.stderr || result.stdout).trim());
  }
  return JSON.parse(result.stdout);
}

export function hasGhAuth() {
  return Boolean(process.env.GH_TOKEN || process.env.GITHUB_TOKEN);
}

export function getRelease(repo, tag) {
  if (!hasGhAuth()) return null;
  const result = ghStatus(['api', 'repos/' + repo + '/releases/tags/' + tag]);
  if (result.status === 0) return JSON.parse(result.stdout);
  const text = (result.stderr + ' ' + result.stdout).toLowerCase();
  if (text.indexOf('404') === -1 && text.indexOf('not found') === -1)
    fail('Could not read release ' + tag + ': ' + (result.stderr || result.stdout).trim());
  const list = ghStatus(['api', '--paginate', 'repos/' + repo + '/releases?per_page=100']);
  if (list.status !== 0) fail('Could not list releases: ' + (list.stderr || list.stdout).trim());
  const releases = JSON.parse(list.stdout);
  if (!Array.isArray(releases)) return null;
  return releases.find((release) => release.tag_name === tag) || null;
}

export function getLatest(repo) {
  if (!hasGhAuth()) return null;
  const result = ghStatus(['api', 'repos/' + repo + '/releases/latest']);
  if (result.status === 0) return JSON.parse(result.stdout);
  const text = (result.stderr + ' ' + result.stdout).toLowerCase();
  if (text.indexOf('404') !== -1 || text.indexOf('not found') !== -1) return null;
  fail('Could not read the latest release: ' + (result.stderr || result.stdout).trim());
}

export function tagCommit(repo, tag) {
  if (!hasGhAuth()) return null;
  const ref = ghStatus(['api', 'repos/' + repo + '/git/ref/tags/' + tag]);
  if (ref.status !== 0) return null;
  const value = JSON.parse(ref.stdout);
  if (!value.object) return null;
  if (value.object.type === 'commit') return value.object.sha;
  const peeled = ghStatus(['api', 'repos/' + repo + '/git/tags/' + value.object.sha]);
  if (peeled.status !== 0) return null;
  const tagValue = JSON.parse(peeled.stdout);
  return tagValue.object ? tagValue.object.sha : null;
}

export function assetMap(release) {
  const result = new Map();
  for (const asset of release.assets || []) {
    result.set(asset.name, {
      name: asset.name,
      bytes: asset.size,
      sha256:
        typeof asset.digest === 'string' && asset.digest.indexOf('sha256:') === 0
          ? asset.digest.slice(7)
          : null,
      state: asset.state,
      url: asset.browser_download_url,
    });
  }
  return result;
}

export function releaseSource(root, repo, tag, required) {
  if (!hasGhAuth()) return null;
  const directory = join(root, '.local', 'release-source', tag);
  rmSync(directory, { recursive: true, force: true });
  mkdirSync(directory, { recursive: true });
  const downloaded = ghStatus([
    'release',
    'download',
    tag,
    '--repo',
    repo,
    '--pattern',
    'release.json',
    '--dir',
    directory,
    '--clobber',
  ]);
  if (downloaded.status === 0 && existsSync(join(directory, 'release.json'))) {
    const value = JSON.parse(readFileSync(join(directory, 'release.json'), 'utf8'));
    if (typeof value.source === 'string') return value.source;
  }
  if (required)
    fail('Published release ' + tag + ' has no release.json; cannot verify its source commit.');
  return null;
}

export function checkRemote(root, repo, plan, published) {
  const release = getRelease(repo, plan.tag);
  if (!release) fail('Release ' + plan.tag + ' does not exist.');
  if (published && release.draft) fail('Release ' + plan.tag + ' is still a draft.');
  if (!published && !release.draft) fail('Release ' + plan.tag + ' is already published.');
  const remote = assetMap(release);
  const local = listFiles(join(root, 'dist', 'desktop')).map((path) => basename(path));
  if (remote.size > 30)
    fail('Release ' + plan.tag + ' has ' + remote.size + ' assets; GitHub allows at most 30.');
  for (const name of local) {
    const entry = remote.get(name);
    if (!entry) fail('Release ' + plan.tag + ' is missing ' + name + '.');
    const path = join(root, 'dist', 'desktop', name);
    if (entry.bytes !== statSync(path).size) fail('Release asset ' + name + ' has the wrong size.');
    if (!entry.sha256) fail('Release asset ' + name + ' has no digest yet.');
    if (entry.sha256 !== sha256File(path)) fail('Release asset ' + name + ' has the wrong digest.');
  }
  return release;
}

export function findTestedRun(runs, treeOf, tree) {
  return (
    runs.find(
      (run) => run.conclusion === 'success' && run.headSha && treeOf(run.headSha) === tree,
    ) || null
  );
}

export function testedCiRun(repo, source) {
  const trees = new Map();
  const treeOf = (sha) => {
    if (!trees.has(sha)) {
      const result = ghStatus([
        'api',
        'repos/' + repo + '/commits/' + sha,
        '--jq',
        '.commit.tree.sha',
      ]);
      trees.set(sha, result.status === 0 ? result.stdout.trim() : null);
    }
    return trees.get(sha);
  };
  const tree = treeOf(source);
  if (!tree) fail('Could not read the tree of ' + source + '.');
  const runs = ghJson([
    'run',
    'list',
    '-R',
    repo,
    '-w',
    'ci.yml',
    '-s',
    'success',
    '-L',
    '40',
    '--json',
    'databaseId,headSha,conclusion,event',
  ]);
  return findTestedRun(runs, treeOf, tree);
}
