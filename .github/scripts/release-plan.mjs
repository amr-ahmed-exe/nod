import { appendFileSync, existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import {
  assertVersion,
  compareVersions,
  fail,
  git,
  gitStatus,
  isSha,
  nextPatch,
  normalizeVideo,
  parseVersion,
  readJson,
  readManifest,
  releaseDigest,
  repoName,
  runtimeRefresh,
  sha256Text,
  canonicalText,
  taggedVersions,
  validateHighlights,
  versionTag,
  writeJson,
} from './release-lib.mjs';
import { getRelease, releaseSource as publishedSource } from './release-gh.mjs';

export function releasePlan(root, env = process.env) {
  const manifest = readManifest(root);
  const head = git(root, ['rev-parse', 'HEAD']);
  const automatic = String(env.NOD_AUTOMATIC_RELEASE || '').toLowerCase() === 'true';
  const releaseSource = head;
  if (!isSha(releaseSource)) fail('The release source is not a full commit: ' + releaseSource);
  const tags = taggedVersions(root);
  const latest = tags[0] || null;
  let version;
  let previousTag;
  let highlights;
  let video;
  if (automatic) {
    previousTag = latest ? latest.tag : manifest.previousTag;
    version = nextPatch(tags.map((entry) => entry.version));
    highlights = validateHighlights(env.NOD_RELEASE_HIGHLIGHTS || '');
    video = normalizeVideo(env.NOD_RELEASE_VIDEO || null, version, releaseSource, highlights);
  } else {
    if (manifest.source !== 'auto') {
      if (!isSha(manifest.source)) fail('desktop/release.json needs a full source commit or auto.');
      if (gitStatus(root, ['merge-base', '--is-ancestor', manifest.source, head]).status !== 0) {
        fail(
          'Release source ' +
            manifest.source +
            ' is not an ancestor of ' +
            head +
            '. Run Release desktop on current main.',
        );
      }
      const changed = git(root, ['diff', '--name-only', manifest.source, head])
        .split(/\r?\n/)
        .filter(Boolean);
      const extra = changed.filter((path) => path !== 'desktop/release.json');
      if (extra.length > 0) {
        fail(
          'Commits since the release source change more than desktop/release.json: ' +
            extra.join(', ') +
            '. Run Release desktop on current main.',
        );
      }
    }
    version = assertVersion(manifest.version);
    previousTag = manifest.previousTag;
    highlights = manifest.highlights;
    video = manifest.video
      ? normalizeVideo({ url: manifest.video.url }, version, releaseSource, highlights)
      : null;
    if (latest && compareVersions(latest.version, version) > 0) {
      fail(
        'desktop/release.json has ' +
          version +
          ', older than the latest tag ' +
          latest.tag +
          '. Run Release desktop on current main.',
      );
    }
  }
  if (!parseVersion(previousTag)) fail('Invalid previousTag ' + previousTag + '.');
  if (compareVersions(version, previousTag) <= 0)
    fail(version + ' must be newer than ' + previousTag + '.');
  const tag = versionTag(version);
  const repository = repoName(root);
  const legacyTag = tag.replace(/^nod-v/, 'v');
  let release = getRelease(repository, tag);
  let releaseTag = tag;
  let legacy = false;
  if (!release && !automatic && legacyTag !== tag) {
    const previousRelease = getRelease(repository, legacyTag);
    if (previousRelease) {
      release = previousRelease;
      releaseTag = legacyTag;
      legacy = true;
    }
  }
  if (release && legacy && release.draft) {
    fail('Legacy draft ' + legacyTag + ' exists. Delete it before building ' + tag + '.');
  }
  if (release && !release.draft && !legacy) {
    const expectedSource = releaseSource;
    const published = publishedSource(root, repository, releaseTag, true);
    if (published !== expectedSource) {
      fail(
        'Tag ' +
          tag +
          ' was already published from ' +
          published +
          ', not ' +
          expectedSource +
          '. Published releases are never replaced.',
      );
    }
  }
  if (!release) {
    const local = gitStatus(root, [
      'rev-parse',
      '--verify',
      '--quiet',
      'refs/tags/' + tag + '^{commit}',
    ]);
    if (local.status === 0)
      fail('Tag ' + tag + ' exists without a GitHub release. Delete it or choose a new version.');
  }
  const targets = ['windows', 'linux'];
  const plan = {
    version,
    tag,
    source: releaseSource,
    preparedFrom: automatic || manifest.source === 'auto' ? head : manifest.source,
    previousTag,
    highlights,
    video,
    targets,
    signingMode: env.NOD_SIGNING_MODE || 'self-signed',
    runtimeRefresh: runtimeRefresh(),
    automatic,
    repository,
    builtAt: new Date().toISOString(),
    releaseState: release ? (release.draft ? 'draft' : 'published') : 'missing',
    releaseNeeded: !release || release.draft,
    metadataSha256: '',
  };
  plan.metadataSha256 = sha256Text(canonicalText(plan));
  writeJson(join(root, '.local', 'desktop-release-plan.json'), plan);
  writeJson(join(root, '.local', 'desktop-release-context.json'), {
    repository: plan.repository,
    source: plan.source,
    preparedFrom: plan.preparedFrom,
    version: plan.version,
    tag: plan.tag,
    previousTag: plan.previousTag,
    metadataSha256: plan.metadataSha256,
    signingMode: plan.signingMode,
    targets: plan.targets,
  });
  return plan;
}

export function writeOutputs(plan) {
  console.log(
    JSON.stringify(
      {
        version: plan.version,
        tag: plan.tag,
        source: plan.source,
        previous_tag: plan.previousTag,
        release_needed: String(plan.releaseNeeded),
        release_state: plan.releaseState,
      },
      null,
      2,
    ),
  );
  if (!process.env.GITHUB_OUTPUT) return;
  appendFileSync(
    process.env.GITHUB_OUTPUT,
    [
      'release_needed=' + String(plan.releaseNeeded),
      'version=' + plan.version,
      'tag=' + plan.tag,
      'source=' + plan.source,
      'prepared_from=' + plan.preparedFrom,
      'previous_tag=' + plan.previousTag,
      'metadata_sha256=' + plan.metadataSha256,
      'runtime_refresh=' + plan.runtimeRefresh,
      'signing_mode=' + plan.signingMode,
      'release_state=' + plan.releaseState,
      '',
    ].join('\n'),
  );
}

function bumpVersion(version, kind) {
  const parts = parseVersion(version);
  if (!parts) fail('Invalid version ' + version + '.');
  if (kind === 'major') return parts[0] + 1 + '.0.0';
  if (kind === 'minor') return parts[0] + '.' + (parts[1] + 1) + '.0';
  if (kind === 'patch' || !kind) return parts[0] + '.' + parts[1] + '.' + (parts[2] + 1);
  fail('Unknown version bump ' + kind + '.');
}

function readText(path) {
  if (!existsSync(path)) fail(path + ' does not exist.');
  return readFileSync(path, 'utf8');
}

export function prepareRelease(root, env = process.env) {
  const tags = taggedVersions(root);
  const latest = tags[0] || null;
  const manifestPath = join(root, 'desktop', 'release.json');
  const current = existsSync(manifestPath) ? readJson(manifestPath) : null;
  const planned = current && parseVersion(current.version) ? assertVersion(current.version) : null;
  const base = latest ? latest.version : '0.0.0';
  const requested = (env.NOD_PREPARE_VERSION || '').trim();
  const version =
    requested === 'major' || requested === 'minor' || requested === 'patch'
      ? bumpVersion(planned && compareVersions(planned, base) > 0 ? planned : base, requested)
      : requested
        ? assertVersion(requested)
        : planned && compareVersions(planned, base) > 0
          ? planned
          : nextPatch(tags.map((entry) => entry.version));
  const previousTag = latest ? latest.tag : env.NOD_PREPARE_PREVIOUS || '';
  if (!previousTag) fail('There is no previous release tag.');
  if (compareVersions(version, previousTag) <= 0)
    fail(version + ' must be newer than ' + previousTag + '.');
  const head = git(root, ['rev-parse', 'HEAD']);
  const source = (env.NOD_PREPARE_SOURCE || '').trim() === 'auto' ? 'auto' : head;
  mkdirSync(join(root, '.local'), { recursive: true });
  const highlightsPath = (env.NOD_PREPARE_HIGHLIGHTS_FILE || '').trim();
  const highlights = validateHighlights(highlightsPath ? readText(highlightsPath) : '');
  const rawVideo = (env.NOD_PREPARE_VIDEO || '').trim();
  let video = null;
  if (rawVideo && rawVideo !== 'null') {
    let parsed;
    try {
      parsed = JSON.parse(rawVideo);
    } catch (error) {
      fail('Video metadata is not valid JSON: ' + error.message);
    }
    video = normalizeVideo(parsed, version, source, highlights);
  }
  const tag = versionTag(version);
  const legacyTag = 'v' + version;
  const repository = repoName(root);
  const existingRelease = getRelease(repository, tag);
  const legacyRelease = getRelease(repository, legacyTag);
  if ((existingRelease && !existingRelease.draft) || (legacyRelease && !legacyRelease.draft)) {
    fail('Tag ' + tag + ' is already published.');
  }
  const existingTag = gitStatus(root, [
    'rev-parse',
    '--verify',
    '--quiet',
    'refs/tags/' + tag + '^{commit}',
  ]);
  const legacyRef = gitStatus(root, [
    'rev-parse',
    '--verify',
    '--quiet',
    'refs/tags/' + legacyTag + '^{commit}',
  ]);
  if (existingTag.status === 0 && !existingRelease) fail('Tag ' + tag + ' already exists.');
  if (legacyRef.status === 0 && !legacyRelease) fail('Tag ' + legacyTag + ' already exists.');
  const manifest = { version, previousTag, source, highlights, video };
  if (String(env.NOD_PREPARE_WRITE || '').toLowerCase() === 'true') {
    writeFileSync(join(root, 'desktop', 'release.json'), JSON.stringify(manifest, null, 2) + '\n');
  }
  const changes = gitStatus(root, ['log', '--format=- %s', previousTag + '..' + head]);
  const notes = [
    '# Nod ' + version,
    '',
    '> Merging this pull request starts Build desktop release and publishes Nod ' +
      version +
      '. Merging is the release approval.',
    '',
    highlights.trimEnd(),
    '',
    '## Source',
    '',
    '- Version: `' + version + '`',
    '- Source commit: `' + source + '`',
    '- Previous release: `' + previousTag + '`',
    '- Release digest: `' + releaseDigest(version, source, highlights) + '`',
    '',
    '## Changes',
    '',
    changes.status === 0 ? changes.stdout.trim() : '- Changes are listed in the GitHub release.',
    '',
    '## Release checklist',
    '',
    '- [ ] CI passed on the source commit',
    '- [ ] Windows installer and runtime are signed or marked unsigned',
    '- [ ] Checksums, update metadata and provenance were verified',
    '- [ ] Release notes were reviewed',
    '',
  ].join('\n');
  writeFileSync(join(root, '.local', 'nod-release-notes.md'), notes);
  if (!env.GITHUB_OUTPUT) return manifest;
  appendFileSync(
    env.GITHUB_OUTPUT,
    [
      'version=' + version,
      'tag=' + tag,
      'source=' + source,
      'previous_tag=' + previousTag,
      'release_digest=' + releaseDigest(version, source, highlights),
      '',
    ].join('\n'),
  );
  return manifest;
}
