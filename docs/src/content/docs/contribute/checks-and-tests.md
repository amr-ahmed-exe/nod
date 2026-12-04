---
title: Checks and tests
description: Choose checks for your change, use the Git hooks, and understand the Rust tests and CI jobs.
sidebar:
  order: 2
---

Choose checks that match the files and behaviour you change. This page explains the available commands, Git hooks, test policy and CI checks.

## Choose the checks

Start with focused checks. Run broader checks only when the change affects shared behavior or the focused checks cannot verify it.

| If you change                              | Check                                                                                                 |
| ------------------------------------------ | ----------------------------------------------------------------------------------------------------- |
| README, contributor instructions, or media | Format the changed text files, check links, and review the rendered text and media.                   |
| Docs site pages, configuration, or code    | Run `pnpm --dir docs build` and review the affected pages.                                            |
| Rust server or runtime                     | Run the focused Rust tests, then Clippy.                                                              |
| Web client                                 | Run `pnpm run typecheck` and `pnpm run lint`, then `pnpm run build` when the change affects bundling. |

For example, check README formatting with:

```sh title="Terminal"
pnpm exec prettier --check README.md
```

To run one Rust test while you work:

```sh title="Terminal"
cargo test --manifest-path nod-rs/Cargo.toml trust_guard_blocks_password_fields
```

## Available application checks

```sh title="Terminal"
pnpm run check
pnpm test
pnpm run build
```

`pnpm run check` runs `pnpm run typecheck`, `pnpm run lint`, `pnpm run check:emoji` and `pnpm run rust:check`. `typecheck` runs `tsc --noEmit` over the React client and build scripts. `lint` runs Oxlint. `check:emoji` rejects emoji outside reactions and channel payloads. `rust:check` runs Clippy on every Rust target and treats warnings as errors.

`pnpm test` runs `cargo test --locked` for `nod-rs`. Set `NOD_TEST_DATABASE_URL` to a disposable PostgreSQL database first. The tests refuse to start without it, never fall back to `DATABASE_URL`, and each test store creates and drops only its own schema. Tests use synthetic values. They don't call a model, a connected account or a real recipient.

`pnpm run test:contracts` runs the contract route tests with the same disposable database. `pnpm run test:ui` runs the Vitest suite for shared UI contracts and the emoji policy.

`pnpm run build` type-checks the web client, builds it into `dist/web`, and builds the setup UI into `dist/desktop-ui` with the setup files at the top level. `pnpm run assemble:rust-web` copies the two bundles into `nod-rs/web` and writes the asset manifest that the Rust build verifies. `nod-rs/web` is generated and not tracked, so run `pnpm run build:rust` or `pnpm run build && pnpm run assemble:rust-web` before `cargo run` or `cargo test`. `NOD_WEB_ROOT` can still point the server at `dist/web`.

To build only the native app:

```sh title="Terminal"
pnpm run build:rust
pnpm run build:headless
```

To check the browser image recipe:

```sh title="Terminal"
pnpm run check:browser
```

### Self-host checks

The source stack and the exported bundle have separate checks. Both need Docker. They run from the repository root, not from inside a container:

```sh title="Terminal"
node deployment/self-host/check.mjs
node deployment/self-host/bundle.mjs .local/server-bundles
node deployment/self-host/check.mjs .local/server-bundles/nod-server-linux-amd64
```

The source check starts from `deployment/self-host/`, builds the stack, and checks authentication, host and origin rules, provider isolation, the runtime proxy, the missing Docker socket, PostgreSQL persistence, workspace and browser volumes, browser actions, a second install, token rotation, and backup and restore. The bundle check adds image loading, `install.sh`, and a fresh project restore.

Use a disposable project and synthetic data. Stop any other stack on the same port first. The checks remove only the project and volumes they create.

## Git hooks

`pnpm install` sets up Git hooks with [Lefthook](https://github.com/evilmartians/lefthook).

| Hook       | What runs                                                                                                                        |
| ---------- | -------------------------------------------------------------------------------------------------------------------------------- |
| Pre-commit | Prettier formats your staged files. If [Gitleaks](https://github.com/gitleaks/gitleaks) is installed, it scans them for secrets. |
| Pre-push   | `pnpm run typecheck` and `pnpm run lint` run in parallel.                                                                        |

Secret scanning skips its generic keyword check in tests and fixtures. Known key formats fail everywhere, so keep test values synthetic.

## Checks for affected areas

| If you change                           | Also run                                                                                                                                             |
| --------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------- |
| `desktop/`                              | A Windows build, then start `nod.exe` and finish setup                                                                                               |
| `Dockerfile.workspace`                  | `pnpm run check:browser` and the self-host source check                                                                                              |
| `Dockerfile.browser`                    | `pnpm run check:browser` and the self-host source check                                                                                              |
| `deployment/self-host/`                 | The source check, then the bundle check in [Self-host bundle](https://github.com/amr-ahmed-exe/nod/blob/main/.github/workflows/self-host-bundle.yml) |
| Docs site pages, configuration, or code | `pnpm --dir docs build`                                                                                                                              |

The **Self-host bundle** workflow builds and checks the Linux AMD64 bundle on `main` when package, container, deployment, or bundled documentation inputs change. Pull requests do not export these release bundles. It also runs each Sunday and on request. To get a bundle for a specific revision, run that workflow on the revision.

The **CI** workflow runs the web type check, Oxlint, the emoji policy check, the UI unit tests and the build, then verifies the Rust web manifest. On Windows and Linux it runs formatting, Clippy, the Rust tests and the contract tests against a disposable PostgreSQL database, then builds the headless crate with no default features. The **Security** workflow scans commits for secrets. The **Build desktop release** workflow repeats the Rust checks on the release commit before packaging.

## Write tests that catch real regressions

Add a test only when it would catch a real regression in one of these areas. Extend the existing module's test block instead of adding a new file.

| Area                  | For example                                                                                                                      |
| --------------------- | -------------------------------------------------------------------------------------------------------------------------------- |
| Core harness          | One thread per owner, saved chat and task sessions, one turn per session at a time, stop, interruption, reset and session rebase |
| Sandbox isolation     | Nothing on the host, no keys in the sandbox, contained paths, the runtime proxy's limits                                         |
| Safety                | Approvals, uncertain actions, Vault fencing, browser step binding and onboarding task cards                                      |
| Owner isolation       | Owner scoping, local access, URL guards, redaction and log values                                                                |
| Integration contracts | Channel delivery, schedule firing, downloads, OAuth completion and updater checks                                                |

Leave out tautological tests, mocks that return what they were told, and tests of UI copy, wording, CSS, constants or configuration. For a change in `src/web`, check it in the running app instead.

## Keep test data synthetic

- Use made-up names, addresses such as `example.com` values and fake keys.
- Use a disposable PostgreSQL database and schema. Never reset or write to your normal local database.
- Never call a live model, a connected account or a real recipient from a test.
- Keep keys, real accounts and private content out of fixtures, logs and screenshots.

## What CI checks

CI reads the changed files on pull requests, merges to `main` and manual runs. The `frontend` job installs with the frozen lockfile, runs the TypeScript check and Oxlint, builds the web client, and stages `nod-rs/web` as an artifact. The `rust` job downloads that artifact and runs on Windows and Linux:

- Clippy on every target, with warnings denied.
- The Rust unit and integration tests.
- Clippy for the headless build with no default features.

The release workflow repeats Clippy and the tests before packaging. The Windows job also needs NSIS from Chocolatey. The Linux packaging job needs WebKitGTK, GTK 3, libsoup 3 and JavaScriptCore development packages.

## Related resources

- [Contribute to Nod](/contribute/)
- [Pull requests](/contribute/pull-requests/)
- [Desktop releases](/contribute/desktop-releases/)
- [Host your own server](/deploy/self-host/)
