---
title: Pull requests
description: Title a pull request, prepare it for review and understand how it reaches a release.
sidebar:
  order: 4
---

This page explains how to title and prepare a pull request, how it gets reviewed and merged, and where a merged change appears.

## Write the title

Use a clear title in the imperative. A Conventional Commit prefix helps release notes group the change:

| Title                                    | What it says                    |
| ---------------------------------------- | ------------------------------- |
| `fix(backend): handle a missing session` | A bug fix in the Rust server    |
| `feat(web): add keyboard controls`       | A new feature in the web client |
| `docs: explain browser approvals`        | A docs change with no scope     |
| `feat(api)!: remove the old route`       | A breaking change               |

Common prefixes are `feat`, `fix`, `perf`, `refactor`, `docs`, `test`, `build`, `ci`, `chore`, `style` and `revert`. The title matters beyond review. Desktop release notes group merged changes by type.

## Prepare the pull request

- **Keep it focused** on one change, and fill in the template.
- **Explain why** the change is needed and how you tested it. Add screenshots or a short video for UI changes. For a new feature, make a [feature video](/contribute/feature-videos/).
- **Call out safety-sensitive changes.** Changes to approvals, the trust check, Vault, the browser bridge, the sandbox or owner isolation get a closer review and need tests.
- **Keep secrets out.** No keys, credentials, real accounts or private content in code, tests, logs or screenshots.
- **Follow the existing style.** Code is English only, and has no comments or JSDoc. The docs use short, plain sentences.
- **Name the changed platform.** Windows desktop and the Linux server have separate feature builds. Don't assume a change works on both.

The template's checklist asks you to review the change, take responsibility for it, and list the checks that apply. That applies whether you or a coding agent wrote it. Documentation and media changes do not need application tests or builds. See [Checks and tests](/contribute/checks-and-tests/) to choose the checks.

## Review and merge

```mermaid
flowchart LR
  open([Open the PR]):::accent --> ci[CI<br/>frontend and Rust]:::muted
  ci --> review[Maintainer<br/>review]
  review --> merge[Squash merge<br/>to main]:::go
  merge --> after[Next desktop release<br/>or server update]:::muted
```

- Workflows from first-time contributors start after a maintainer approves them.
- A maintainer reviews every change.
- Use a squash merge for a normal pull request. Merge commits are also allowed. Rebase merges are turned off.
- Keep the pull request title as the commit title when you merge.
- A Rust or web change must pass **CI**. A change that only edits text must pass the docs build and formatting.

:::note[For maintainers]
Require **CI** on `main`. In the merge settings, use the pull request title and a blank body for squash merges and merge commits. In the Actions settings, keep the default workflow permissions read-only and grant permissions in each workflow.
:::

## From merge to release

Merged app changes reach desktop users in the next desktop release. A maintainer adds `desktop/release.json` for the new version to a pull request; merging it publishes one GitHub release without running CI again. Windows apps then update on their own. Linux graphical clients update from the release when configured for a server. A self-hosted Linux server follows the [server update procedure](/deploy/server-operations/); merging does not update a running server. See [Desktop releases](/contribute/desktop-releases/).

Merged docs changes deploy with the docs site and do not need a desktop release.

## Related resources

- [Contribute to Nod](/contribute/)
- [Checks and tests](/contribute/checks-and-tests/)
- [Desktop releases](/contribute/desktop-releases/)
- [Write docs](/contribute/write-docs/)
