---
title: Conversation traces
description: What a local development trace stores, how to turn it on, and when Nod deletes it.
sidebar:
  order: 12
---

Conversation traces are a local development aid in this Rust build. Nod never sends them to n8n, LangSmith or another service.

## Turn traces on or off

Set `NOD_DEVTOOLS` in the environment Nod starts from. Then open **Settings → Privacy & data** and turn on **Share conversation traces**.

- Without `NOD_DEVTOOLS`, the switch has no effect and `/api/traces` returns nothing.
- A source install or server reads the variable from its process environment. The desktop app reads it when it launches.
- Turning the switch off stops new traces. Existing rows stay until they expire or you delete the database.

## What a trace contains

Each captured model request writes one row to the `turn_traces` collection in `nod.sqlite3`. A row is keyed to its turn and contains:

- the prompt, the system prompt, and up to the last 16 history messages;
- the tool names, descriptions and schemas the model could use, and up to 24 tool calls;
- each call's arguments and result, clipped and redacted;
- the model's reply and thinking text;
- the provider, model, input and output token counts, and known cost;
- a fixed error class when the request failed.

Nod clips long text before storage. Images are not stored.

## What Nod removes first

The redactor runs before a value is stored. It removes:

- saved model keys and app credentials it can read from the local database;
- `NOD_VAULT_KEY`, `NOD_AUTH_TOKEN` and `NOD_TRACES_TOKEN` values from the process environment;
- the owner's home-folder path, replaced with `~`;
- token-shaped text such as `sk-...`, `Bearer ...` and common API-key prefixes.

Redaction is best effort. A name, address, account identifier or short secret can remain. A trace is pseudonymised, not anonymous. Treat the database as private.

## Retention and access

Nod deletes a trace row 14 days after it is written. `DELETE /api/traces` clears the collection.

The view is at `GET /api/traces` and `GET /api/turns/<turn>/trace`. Every route is owner-scoped: another owner in the same database can't read the row. The server also requires the same owner token as every other `/api` route.

There is no upload, no receiver URL and no trace token to configure. `NOD_TRACES_TOKEN` is reserved by older configuration and is not read by this build.

## Where this is enforced

[`nod-rs/src/api/traces.rs`](https://github.com/amr-ahmed-exe/nod/blob/main/nod-rs/src/api/traces.rs) captures, redacts, lists, reads and deletes a trace. [`nod-rs/src/runtime/errors.rs`](https://github.com/amr-ahmed-exe/nod/blob/main/nod-rs/src/runtime/errors.rs) holds the redactor. [`nod-rs/src/db.rs`](https://github.com/amr-ahmed-exe/nod/blob/main/nod-rs/src/db.rs) stores the row.

## Related resources

- [Your data and privacy](/trust/privacy/)
- [Security model and limits](/trust/security-model/)
- [Configuration](/deploy/configuration/)
- [Analytics](/deploy/analytics/)
