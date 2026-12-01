---
title: Task sessions
description: What this Rust build does instead of separate agent task sessions.
sidebar:
  order: 5
---

Separate agent task sessions are not available in this Rust build.

Each bot has one chat thread and one workspace folder. A message runs one turn there. A schedule saves a prompt and a bot. When it fires, it uses that bot's instructions and memory but a fresh schedule thread and workspace: its history is one prompt, and its result goes to the schedule's run record, not the bot's chat. There is no task transcript, task folder, task ledger or coordinator model call.

## What that means

- A schedule's run sees the bot's instructions and memory, not the bot's chat messages or workspace files.
- A schedule run doesn't use the bot's chat history and doesn't post a chat message. A run that comes due while Nod was stopped too long is saved as skipped instead.
- Files a schedule writes stay in its own schedule workspace; a chat turn doesn't read them.
- There is no task card, task progress checklist, task-specific **Stop**, or task reply target.
- The `tasks` API exists but the Rust agent doesn't create task records. The Scheduled page shows schedules and their runs.

## Where work does stay separate

- The workspace and browser are separate from your Windows files unless you turn on [local files](/connect/local-files/).
- Each schedule keeps its own prompt, model, time zone, enabled state, revision and run history.
- A connected app reads through its own account and tool. A browser step needs its own approval card.

## Related resources

- [Threads and turns](/how-it-works/threads-and-turns/)
- [Schedules](/use/schedules/)
- [Workspace and files](/use/workspace/)
- [Architecture](/how-it-works/architecture/)
