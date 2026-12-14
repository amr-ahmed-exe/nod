import { appendFileSync } from 'node:fs';
import { join } from 'node:path';
import { fail } from './release-lib.mjs';
import { testedCiRun } from './release-gh.mjs';
import { draftRelease } from './release-publish.mjs';
import { releasePlan, writeOutputs } from './release-plan.mjs';
import { stageRelease, verifyStaged } from './release-stage.mjs';

const root = process.cwd();
const command = process.argv[2];

function stageOutputs(stage) {
  const path = process.env.GITHUB_OUTPUT;
  if (!path) return;
  appendFileSync(
    path,
    [
      'asset_count=' + stage.assets.length,
      'version=' + stage.plan.version,
      'tag=' + stage.plan.tag,
      'source=' + stage.plan.source,
      'runtime_fingerprint=' + stage.windows.runtime.fingerprint,
      'installer_sha256=' + stage.windows.installer.sha256,
      'stage_dir=' + stage.stageDir,
      '',
    ].join('\n'),
  );
}

try {
  if (command === 'plan') {
    const plan = releasePlan(root);
    writeOutputs(plan);
    if (!plan.releaseNeeded)
      console.log('Release ' + plan.tag + ' is already published; nothing to build.');
    else console.log('Planning Nod ' + plan.version + ' from ' + plan.source + '.');
  } else if (command === 'stage-all') {
    const stage = stageRelease(root);
    verifyStaged(root, stage.plan);
    stageOutputs(stage);
    console.log(
      JSON.stringify(
        {
          version: stage.plan.version,
          tag: stage.plan.tag,
          assets: stage.assets,
          installer: stage.windows.installer,
          runtime: stage.windows.runtime,
        },
        null,
        2,
      ),
    );
  } else if (command === 'tested-ci') {
    const source = process.env.NOD_RELEASE_SOURCE || '';
    const run = testedCiRun(process.env.GITHUB_REPOSITORY || '', source);
    if (run)
      console.log('CI run ' + run.databaseId + ' already tested the tree of ' + source + '.');
    else console.log('No passing CI run tested the tree of ' + source + '.');
    if (process.env.GITHUB_OUTPUT)
      appendFileSync(process.env.GITHUB_OUTPUT, 'run_id=' + (run ? run.databaseId : '') + '\n');
  } else if (command === 'draft-all') {
    await draftRelease(root);
  } else {
    fail('Unknown command ' + command + '. Use plan, tested-ci, stage-all or draft-all.');
  }
} catch (error) {
  console.error(error.message);
  process.exit(1);
}
