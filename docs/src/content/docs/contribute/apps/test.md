---
title: Test the app
description: Check an app folder against the Rust loader and keep its sample data synthetic.
sidebar:
  order: 7
---

This Rust build has no `check:apps` command, no app test runner, but the tests run against a disposable PostgreSQL database. An app folder is validated when the Rust server loads it.

## Check the folder

Add the folder under `src/apps/<slug>/` with:

- `plugin.json`;
- `io.n8n.nod/app.json`, which Nod reads;
- `io.n8n.nod/contract.json` and `io.n8n.nod/icon.svg`.

Then run:

```sh
pnpm run build
cargo test --manifest-path nod-rs/Cargo.toml
pnpm run rust:check
```

The app loader is in `nod-rs/src/api/apps.rs`. It rejects a manifest whose `$schema` isn't `https://nod.n8n.io/docs/schemas/apps/v1/app.schema.json`, whose contract isn't `https://nod.n8n.io/docs/schemas/apps/v1/contract.schema.json`, or whose required display and setup fields are missing. JSON Schema in the manifest is checked when the app is connected.

A change that adds or edits a tool should have a Rust test in `nod-rs/src/api/apps.rs`. Use a synthetic result and cover malformed JSON, a missing tool, an error status and an unexpected extra field. Don't add a test that only compares the manifest to itself.

## Try the app in the app

1. Start a source install and open **Apps**.
2. Connect a disposable account.
3. Run one read and confirm the result appears as untrusted data.
4. Disconnect and reconnect the account.
5. Remove the account and confirm the credentials are gone.

Never use a live account, a real recipient or a production key. If the provider can't be used safely, record that the acceptance test is blocked and why.

## Provider acceptance is separate

- It doesn't run the provider's CLI.
- It doesn't test an OAuth callback against a real service.
- It doesn't compare the app with an upstream TypeScript implementation.
- It doesn't check the app page at mobile width, because that is UI copy.

## Related resources

- [Build an app for Nod](/contribute/apps/)
- [App format](/contribute/apps/format/)
- [Checks and tests](/contribute/checks-and-tests/)
- [Apps with Composio](/connect/apps/)
