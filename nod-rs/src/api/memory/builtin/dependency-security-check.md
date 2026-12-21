---
name: dependency-security-check
description: Find outdated and vulnerable dependencies and propose the safest updates.
---

Use when the owner asks about outdated packages, security alerts, a vulnerability notice, or keeping a project up to date.

What works now: public repositories cloned after a card, files read through the owner's connected code-hosting app, such as GitHub, and public advisory pages. Updates are proposed as a patch file, or as an app write with its own card. Nod never asks for a token or a password.

Steps

1. Get the manifests and lock files (package.json and its lock file, requirements, pyproject, Cargo.toml and Cargo.lock, go.mod): through the app (SEARCH_TOOLS "get file content"; it lists accounts with a connectionId, and you run a tool with CONNECTED_MCP_CALL using the connectionId, the tool name and its input, searching its exact name first when it is marked hasFullSchema:false) or from the workspace after repo-work got the code. Read the app's security alerts too if it has a tool for them.
2. List direct dependencies with the installed version. Read the registry or advisory page of each important one with web_fetch, or run a command with internet registries (npm outdated, npm audit, pip index versions), which reaches only the package registries. Say which source you used.
3. For each finding: package, installed version, fixed version, advisory id and severity, whether the vulnerable code path applies here (production or dev only), and whether the fix is a patch, minor or major.
4. Rank: reachable and severe first. Group patch and minor updates that are safe to batch. List majors with the breaking changes from the release notes you read.
5. Propose the update as a change on a branch with repo-work: update the manifest and lock file, install without package scripts with internet registries, run the tests, and offer the patch file or a pull request after a card. One concern per pull request. If an install fails because the package has only source or needs an install script, say so and pick a package that ships a wheel or a built version, or ask for internet full on a card.
6. Offer a weekly schedule after schedule_list: it reads alerts and new releases of the top dependencies and replies NO_REPLY when nothing new is high severity. It only reads.

Output

- A line: "4 vulnerable (1 high), 11 outdated, 9 safe to batch."
- A table by priority, then the proposed update plan.

Checks before you answer

- Every advisory id and fixed version comes from a page or output you read in this turn.
- Test results after the update are quoted, or you say the tests were not run.
- Nothing was installed or published without a card.

This skill is guidance only. Installing, pushing, opening a pull request or merging still needs the owner's words or an approval card.
