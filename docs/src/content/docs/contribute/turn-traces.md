---
title: Turn traces
description: See every model call a turn makes, with the system prompt, tools, messages, response, tokens and cost.
sidebar:
  order: 10
---

When you change a prompt, a tool or how a turn runs, you need to see what the model actually received. Turn traces show it beside the chat, one model call at a time, without leaving the app.

The short version: set `NOD_DEVTOOLS`, turn on **Share conversation traces** in **Settings > Privacy & data**, then select **Show trace** in the chat toolbar.

## When traces are on

Traces need both `NOD_DEVTOOLS` in the environment Nod starts from and the **Share conversation traces** switch in **Settings > Privacy & data**.

- Without `NOD_DEVTOOLS`, the switch has no effect and `/api/traces` returns nothing.
- A source install or server reads the variable from its process environment. The desktop app reads it when it launches.
- Turning the switch off stops new traces. Existing rows stay until they expire or you delete the database.
- Nod stores every model call made inside a turn, whether or not the panel is open. Work that starts after a turn ends is not part of it.

## What the panel shows

The header shows the turn's duration, model calls, tool calls, input tokens, output tokens and cost. Pick an earlier turn from the list under the title, or keep **Latest turn** to follow new work.

`GET /api/traces` lists the same turns. **Full screen** in the panel header fills the window with the trace; **Exit full screen** or Escape puts it back beside the chat.

| Tab           | What it shows                                                                                                                        |
| ------------- | ------------------------------------------------------------------------------------------------------------------------------------ |
| Timeline      | Each model call on a shared time scale: the model, duration, tokens and cost, and the tool calls it asked for. Below it, turn steps. |
| System prompt | The full system prompt the selected call sent.                                                                                       |
| Tools         | Every tool the call offered, with its description and full input schema, and roughly how many tokens each costs.                     |
| Messages      | Every message in the request, in order, including the owner context, tool results and thinking, then the model's response.           |
| Raw           | The whole stored trace for the turn as JSON, with a copy button.                                                                     |

Select a call on the timeline to open its messages. The other tabs follow the selected call, or the first call when none is selected.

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

The views are `GET /api/traces` and `GET /api/turns/<turn>/trace`. Every route is owner-scoped: another owner in the same database can't read the row. The server also requires the same owner token as every other `/api` route.

There is no upload, no receiver URL and no trace token to configure. `NOD_TRACES_TOKEN` is reserved by older configuration and is not read by this build.

## Where this is enforced

[`nod-rs/src/api/traces.rs`](https://github.com/amr-ahmed-exe/nod/blob/main/nod-rs/src/api/traces.rs) captures, redacts, lists, reads and deletes a trace. [`nod-rs/src/runtime/errors.rs`](https://github.com/amr-ahmed-exe/nod/blob/main/nod-rs/src/runtime/errors.rs) holds the redactor. [`nod-rs/src/db.rs`](https://github.com/amr-ahmed-exe/nod/blob/main/nod-rs/src/db.rs) stores the row.

## Related resources

- [Conversation traces](/trust/conversation-traces/)
- [Your data and privacy](/trust/privacy/)
- [Security model and limits](/trust/security-model/)
- [Configuration](/deploy/configuration/)
