---
title: Test on Windows runners
description: Run the Windows checks on your branch, repeat a failure on a runner, and build the Windows app from your branch.
sidebar:
  order: 3
---

GitHub's `windows-latest` runners are Windows Server machines with WSL 2, so they can run the Windows checks. Use one when a problem depends on Windows and you can't reproduce it on your own computer.

## Run CI on your branch

<Steps>

1. Push your branch.

2. Start CI on it.

   ```sh title="Terminal"
   gh workflow run ci.yml --ref <your-branch>
   ```

3. Wait a few seconds, then find the run and watch it.

   ```sh title="Terminal"
   gh run list --workflow ci.yml --branch <your-branch> --event workflow_dispatch --limit 1
   gh run watch <run-id>
   ```

</Steps>

CI has a frontend job and a Rust matrix. The matrix runs on `windows-latest` and `ubuntu-24.04`. On Windows it runs:

```sh title="Windows job"
cargo clippy --manifest-path nod-rs/Cargo.toml --all-targets -- -D clippy::all -D warnings
cargo test --manifest-path nod-rs/Cargo.toml
```

It also checks the headless build on both platforms. CI doesn't install the app, start WSL, or save a startup log. If the failure needs a real install, build the app on a Windows machine or use a probe workflow.

## Repeat a failure on a runner

When CI doesn't reproduce the problem, run the step yourself on a runner. Don't open a pull request for a probe branch.

<Steps>

1. Create a branch such as `probe/windows-startup`.

2. Add a workflow that runs only on pushes to that branch. Keep the permissions minimal.

   ```yaml title=".github/workflows/probe-windows.yml"
   name: Probe Windows
   on:
     push:
       branches: [probe/windows-startup]
   permissions:
     contents: read
   jobs:
     probe:
       runs-on: windows-latest
       timeout-minutes: 30
       steps:
         - uses: actions/checkout@v4
         - run: pnpm install --frozen-lockfile
         - run: pnpm run build
         - run: pnpm run release:windows
   ```

3. Push the branch, watch the run, change the workflow, and push again.

4. Delete the branch when you're done.

   ```sh title="Terminal"
   git push origin --delete probe/windows-startup
   ```

</Steps>

If Git refuses a workflow change, run `gh auth refresh -s workflow`, then push again.

## Build the Windows app

On a Windows machine with the repository checked out:

```sh title="Terminal"
pnpm install
pnpm run build
pnpm run release:windows
```

The build reads the version from `desktop/release.json` and writes the installer and runtime assets to `dist/windows`. The release rail and signing rules are in [Desktop releases](/contribute/desktop-releases/).

## Runner differences

- Every process runs elevated. A bug that depends on a standard user may not appear.
- Defender real-time scanning may be off. Turn it on when the problem involves a slow first start.
- The runner never sleeps, so it can't test sleep or wake.
- Some desktop features need a signed-in Windows user. Use a probe workflow only for the part you can reproduce.

## Related resources

- [Windows desktop](/windows/)
- [Debug a Windows problem](/windows/debug/)
- [Checks and tests](/contribute/checks-and-tests/)
- [Desktop releases](/contribute/desktop-releases/)
