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

### Check startup size

The web build follows static imports and counts each generated script and style once. The chat limit includes the web entry, the workspace and the optional 3D avatar renderer with its worker.

- Sign-in can use 63,000 bytes before compression and 19,000 bytes with Brotli. The sign-in page loads every color theme, including AMOLED, semi-AMOLED and Catppuccin Mocha.
- The scripts and styles for the first messages and the editor can use 500,000 bytes before compression and 140,000 bytes with Brotli. The full chat limit also includes these files.
- The web entry for a user who has signed in can use 550,000 bytes before compression and 150,000 bytes with Brotli.
- The web entry and the shared workspace can use 1,000,000 bytes before compression and 275,000 bytes with Brotli.
- Chat can use 1,790,000 bytes before compression and 485,000 bytes with Brotli.
- With usage sharing on, chat can use 2,200,000 bytes before compression and 590,000 bytes with Brotli.
- With surveys enabled, chat can use 2,350,000 bytes before compression and 645,000 bytes with Brotli.

The build saves Brotli copies of web startup files of 1,024 bytes or more. The Brotli check counts smaller files at their full size. The Rust server sends the Brotli copy when the browser accepts Brotli and compresses other text files with gzip. It sends HTML with `Cache-Control: no-cache` because the page can change when the user signs in.

If the build exceeds a limit, check which imports brought a page or a tool into startup. Load the feature and its styles when the user opens it. Keep shared controls and styles available to all the pages that use them. Import icons used at startup from `common-icons.ts` so the full icon catalog stays out of the workspace.

Check the Network panel with an empty browser cache and again after a reload. Include scripts and styles that load after the session check. Check a text chat first. Then open a chat with HTML, audio, stickers and a chart to check the files that load on demand. Check that the composer accepts input while the chart loads. Open the bot settings, the avatar editor and the new room dialog. Check that Escape closes each panel and that the name field has focus when you create a bot. The browser can reuse versioned files until a build changes their names.

On a self-hosted server, a browser visit without a session gets a small sign-in page. The build makes the form from the React component. Check that the form works before the browser downloads React. Try an invalid token, then a valid token. Check that only one request goes to `/api/access` for each attempt. Open an access link. Check that the browser removes the key from the address and opens the app. The privacy page must also work without a session. The desktop app and requests without browser navigation headers use the full web entry.

For a signed-in browser visit to `/`, the server sends the chat page. The browser can then download the editor during the session check. The page has no user data. Check that it shows no messages or drafts until the session check confirms the owner and setup. The sign-in page must skip the editor. Open Settings, Pages, Scheduled, Jobs, Apps, Channels, Usage and Vault from a new tab. Each page must skip the chat editor until you open a chat.

Check that the browser starts the session check before it needs React. If you open a link with an access key, the access request must finish first. At `/`, the first session request includes `X-Nod-Initial-State: chat`. Check that other pages omit this header. After onboarding, the server includes the main chat in `initialState`. If the chat read fails, the session omits it and the browser uses `/api/state`, which reports the specific error. Check that an account change during startup cancels the old requests and discards the old chat.

Open an idle text chat with a valid session. Delay the workspace script. Up to six recent messages and the editor can appear first. Type a draft, select a word and let the workspace load. Check the selection and undo the edit. Try this with an input method that combines keystrokes into a character. The editor must wait for the character before it moves.

Press Enter while the workspace loads. The message must wait for the chat controls. Select Cancel and check that the browser sends no message. Repeat without cancellation and check for one message request. Change the account or thread before the workspace opens and check that the draft and send request do not go to the new chat.

Check that the full controls open directly for pending approvals, verification requests, active work and recent attachments. Try a draft with a reply or a file. Check the desktop app separately. It uses the regular web entry.

Type a plain draft in chat and in the feedback form. The formatting menu script must load only when you select text. Delay the script. Select a word and use Control+K or Command+K. Type the link immediately. Check that the selected word stays in the draft. Block the script and check that you can still edit the draft.

Count fonts separately from scripts and styles. Start with a basic Latin chat and a code sample. Check that each font loads once. Add accented letters, combining marks and Cyrillic text. Check the line breaks and spacing after the full fonts load. Block the small files and check that the full fonts still work.

When the event stream opens, its first refresh carries the event revision that `/api/state` also returns. Any event other than a trace changes the revision. An idle chat needs one state read. If the session includes the chat, the browser skips the first request to `/api/state`. If the chat changes before the stream opens, the client must read the state again. Check reconnection and account changes separately.

### Update the web fonts

If you change Geist or Geist Mono, make the small files again from the full fonts. Keep `public/fonts/Geist-OFL.txt` with them. Use the character ranges in `src/web/lib/fonts.ts`. The current files use FontTools 4.69.1 and Brotli 1.2.1. You only need these tools to make the font files.

```sh title="Terminal"
for face in Geist GeistMono; do
  pyftsubset "public/fonts/$face-Variable.woff2" \
    --flavor=woff2 --layout-features='*' --name-IDs='*' --name-languages='*' \
    --notdef-outline --recommended-glyphs --no-recalc-timestamp \
    --output-file="src/web/fonts/$face-Core.woff2" \
    --unicodes='U+0-7F,U+A0,U+B7,U+2013-2014,U+2018-2019,U+201C-201D,U+2022,U+2026,U+20AC,U+2190-2193,U+21E7,U+2212,U+25CF,U+F8FF,U+FB00-FB04'
done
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

The **CI** workflow runs the web type check, Oxlint, the emoji policy check, the UI unit tests, the release script tests and the build, then verifies the Rust web manifest. On Windows and Linux it runs formatting, Clippy, the Rust tests, including the contract tests, against a disposable PostgreSQL database, then builds the headless crate with no default features. The **Security** workflow scans commits for secrets and audits the Rust, web and docs dependencies. It fails on a high or critical Node advisory, including one in a development dependency, because the web client is bundled from them. The **Build desktop release** workflow reuses the passing CI run for the same files, starts CI only when there is none, then packages.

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

CI runs on pull requests and manual runs, not again after a merge to `main`; a desktop release reuses the pull request's run (see [Desktop releases](/contribute/desktop-releases/)). The `frontend` job installs with the frozen lockfile, runs the TypeScript check and Oxlint, builds the web client, and stages `nod-rs/web` as an artifact. The `rust` job downloads that artifact and runs on Windows and Linux:

- Clippy on every target, with warnings denied.
- The Rust unit and integration tests.
- Clippy for the headless build with no default features.

The release workflow packages without repeating these checks. Its Windows job also needs NSIS from Chocolatey. The Linux packaging job needs WebKitGTK, GTK 3, libsoup 3 and JavaScriptCore development packages.

## Related resources

- [Contribute to Nod](/contribute/)
- [Pull requests](/contribute/pull-requests/)
- [Desktop releases](/contribute/desktop-releases/)
- [Host your own server](/deploy/self-host/)
