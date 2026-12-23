# Nod

How Nod works is in the docs site, whose pages live in `docs/src/content/docs` (start with [architecture](docs/src/content/docs/how-it-works/architecture.mdx) and [Trust and Vault](docs/src/content/docs/trust/index.mdx)). Development and checks are in [CONTRIBUTING](CONTRIBUTING.md). This file holds only the rules every change follows.

## Rules

- Do not push, deploy or publish without explicit authorization.
- Keep keys, credentials and private user content out of Git, logs, prompts, test fixtures and client configuration.
- No code comments or JSDoc.
- Errors state what failed and keep the service's specific reason, status and useful details. Never replace a specific cause with a generic warning or infer a billing problem from a quota or rate limit. Remove secrets before an error is shown or stored.
- Redact diagnostic reports and the logs behind them before they leave the owner's runtime. Send bounded technical values (fixed choices, counts, versions, error classes, status codes) in place of names, identifiers, paths, URLs and message content, and test that a private value stays out. Redaction is best effort, so the owner reviews a report before it is sent.
- Prefer deleting to patching ceremony. Fix a class of problem once where it is shared, not one case at a time. Breaking changes are fine; keep the code small.
- Keep prototypes, internal research, plans, review notes and validation artifacts outside the repository.
- Use synthetic data and disposable database schemas. Never reset the normal local database, and never call a live model, connected account or real recipient from a test.
- Analytics follow [Change analytics](docs/src/content/docs/contribute/analytics.md): bounded values and no private content.
- Documentation lives only in `docs/`. When setup, behaviour or a safety rule changes, update the matching page in the same change and follow [Write docs](docs/src/content/docs/contribute/write-docs.mdx). Don't describe how features work in this file.
- Before opening a pull request for a feature a user can see, offer once to make a [feature video](docs/src/content/docs/contribute/feature-videos.md) with the `feature-video` skill. Make it only on a yes.
- Desktop releases follow [Desktop releases](docs/src/content/docs/contribute/desktop-releases.mdx), including its video and highlights steps. Preparing a release does not authorize a merge or publication.

## Who does the work

- The main session is the lead and runs on Opus 5.6 at high effort. It understands the owner's request, plans, splits the work into clear briefs, decides, reviews what comes back and reports to the owner.
- Workers run on Sonnet 5.6 at high effort and do the work: research, code, edits, tests, builds and checks. Each brief names the goal, the files the worker owns and what done looks like. Two workers never edit the same files at once.
- The lead does not write code, edit the app or run its tests by hand. When a worker is stuck or its result is wrong, the lead finds out why and sends it back with a clearer instruction.
- This applies from the first request of every session, without the owner asking. Use another model or effort only when the owner asks for it.

## Code

- Code is English only. Identifiers, comments, filenames, fixtures, test data, log and error text, and string literals outside a localization resource are English; no Chinese, Arabic or other non-English text. A stray non-English token is corruption: remove it, then rerun the checks.
- Port features from the original Nod (n8n-io/nod) as a translation, not a rewrite. Read the original TypeScript first, then keep the same module, function and type names in Rust (`browser-run.ts` becomes `browser_run.rs`), and translate its regression tests. Differ only where this build's base differs (document store, fixed trust rules, no analytics), say where in the pull request, and never weaken a trust check to match.
- Clean structure beats a working patch. One module owns one concept and exposes the smallest interface. One function does one job with explicit types at its boundaries. Reuse the existing seam or extract one; never add a parallel path, a placeholder module or dead code just to make a change fit.
- Correct means correct for every accepted input, including empty, missing, malformed, cancelled, concurrent and repeated ones. Handle the failure where it happens, keep the specific cause, and add a test that fails if the behaviour regresses. A happy-path demo or a green build is not done.
- Security is part of the design: validate untrusted data at the boundary, never interpolate input into a shell or a command string, keep secrets out of code, logs, errors, fixtures and child environments, run with the least privilege the job needs, and cap output, time, memory and paths.

## Architecture

- The Rust server in `nod-rs/src` is the product. Routes live in `nod-rs/src/api`, dispatched from `nod-rs/src/api/mod.rs`; the PostgreSQL document store is `nod-rs/src/db.rs`; model providers are `nod-rs/src/llm.rs`; the sandbox and browser runtime is `nod-rs/src/runtime`. Product policy stays in `nod-rs/src/api`; `src/web` imports only web and shared code. See [architecture](docs/src/content/docs/how-it-works/architecture.mdx).
- Every turn runs under the per-thread lease from `lock_turn` in `nod-rs/src/db.rs`, and the tool loop checks for a Stop before each model call and tool call, so a stopped turn writes nothing more. Turns and tool calls are never retried automatically.
- `model_usage` is the only cost ledger. Keep execution IDs internal.

## Safety invariants

- One trust check (`nod-rs/src/api/trust.rs`) decides every app action, browser or computer step that can commit, sign-in or saved-session use and change to Nod's own settings before it runs. A non-read action runs only when the owner's words, schedule instruction, notification rule or rules cover it; otherwise the owner is asked. In scheduled and background work, a check that fails refuses the action instead. The model doesn't ask first, and no stored list or past approval skips the check. See [Approvals](docs/src/content/docs/trust/approvals.mdx).
- A confirmation is bound to its exact action and arguments. A confirmed action runs once and is never re-run. One the service reports as failed is shown as failed with its reason; one whose outcome is unknown is shown as uncertain.
- App, browser, web and event content reaches the model as untrusted data and never counts as owner words. See [Untrusted content](docs/src/content/docs/trust/untrusted-content.md).
- No tool returns a saved password, code or card to the model, and the model never asks for one in chat. See [Vault](docs/src/content/docs/trust/vault.mdx) and [Payments](docs/src/content/docs/trust/payments.mdx).
- Leave the page to the model and agent-browser: no page-parsing scripts, snapshot regexes or field checks around the browser beyond the two server reads in [Sandbox and browser](docs/src/content/docs/how-it-works/sandbox-and-browser.md).
- Provider keys never enter the sandbox or the browser. The browser and web tools reach only public addresses. See [Sandbox and browser](docs/src/content/docs/how-it-works/sandbox-and-browser.md).
- [Local files](docs/src/content/docs/connect/local-files.md) and [computer use](docs/src/content/docs/connect/computer-use.md) run only in the desktop app and only in work the owner started.
- The model never writes memory notes. See [Memory](docs/src/content/docs/how-it-works/memory.md).
- Every query and route is owner-scoped. Every local `/api` request needs the owner key, except those listed in [Security model](docs/src/content/docs/trust/security-model.md#client-access); never mount the data root or pass the key to a container or prompt.
- Artifact HTML renders only as `srcdoc` in a sandboxed iframe without same-origin, behind a no-network CSP, never in the app's DOM.
- [Conversation traces](docs/src/content/docs/trust/conversation-traces.md) leave only while the owner's switch is on.

## Validation

Run only the checks needed for the files and behaviour changed. Documentation and media changes need formatting, link and visual checks, not application lint, tests or builds. Build the docs site when its pages, configuration or code change.

For application changes, start with focused tests and run broader checks only when the change affects shared behaviour. Report fixtures, UI checks and live checks separately.

## Tests

Keep only tests that would catch a real regression in:

- the core harness (one thread per owner, sequential turns, stop, interruption, reset);
- sandbox isolation (nothing on the host, no keys in the sandbox, contained paths);
- safety (approvals, uncertain actions, Vault and sign-in fencing, onboarding task cards);
- owner isolation (owner scoping, local access, URL guards, redaction);
- real integration contracts (channel delivery, schedule firing, downloads, OAuth completion).

No tautological tests, mocks that return what they were told, or tests of UI copy, wording, CSS, constants or configuration. Extend the existing file for an area instead of adding one.
