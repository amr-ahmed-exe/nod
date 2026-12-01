---
title: Proactivity engine
description: Why this Rust build doesn't run a background observer or prepare work on its own.
sidebar:
  order: 8
---

The proactivity engine is not part of this Rust build.

Nod doesn't read your apps on a timer, watch for new email, prepare private drafts in the background, or start a task from an app event. The only work that starts without a message is a [schedule](/use/schedules/) you created.

## What it means

- Nod reads a connected app only when your message asks it to.
- A reading runs in the chat turn that asked for it, or in the schedule run that asked for it.
- Nothing waits for you between turns. There is no private preparation queue and no nudge to approve.
- A new email or calendar change doesn't start work. Ask Nod to check it.
- A schedule can read and draft on its own. It can't change a connected app, a web page or a local file.

## Why

The Rust server runs a turn when a request arrives. It has no always-on observer, source queue or background preparation allowance. Saying otherwise would promise work the process doesn't do.

For repeated work, a schedule is the supported path. See [Schedules](/use/schedules/) and [Scheduled work](/use/tasks/).

## Related resources

- [Schedules](/use/schedules/)
- [Scheduled work](/use/tasks/)
- [Threads and turns](/how-it-works/threads-and-turns/)
- [The agent runtime](/how-it-works/agent-runtime/)
